//! One sandbox with one script in it.
//!
//! The script is evaluated once, and its variables live as long as the session: for one request, or
//! from the first to the last event of one response. There is no file system, no process, no timer
//! and no module loader. `Monoize.fetch` and `console` are the only ways out.

use super::subject::Subject;
use crate::custom_transforms::SandboxLimits;
use monoize_core::ssrf::UntrustedHttpClient;
use rquickjs::context::EvalOptions;
use rquickjs::function::IntoJsFunc;
use rquickjs::{Context, Ctx, Exception, FromJs, Function, Object, Runtime, TypedArray};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The name of the script in a stack trace.
const SOURCE_NAME: &str = "transform.js";

pub struct Session {
    context: Context,
    shared: Arc<Mutex<Shared>>,
    limits: SandboxLimits,
}

/// What the functions of the host work with.
struct Shared {
    subject: Subject,
    deadline: Instant,
    fetches_left: u32,
}

/// Where a script runs, for its fetches and its log lines.
pub struct Host {
    pub script_id: String,
    /// Absent while a script is only checked.
    pub http: Option<UntrustedHttpClient>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    pub fn open(source: &str, host: Host, limits: SandboxLimits) -> Result<Self, String> {
        let shared = Arc::new(Mutex::new(Shared {
            subject: Subject::default(),
            deadline: Instant::now() + limits.timeout,
            fetches_left: limits.fetch_max_calls,
        }));
        let start = || {
            let runtime = Runtime::new()?;
            runtime.set_memory_limit(limits.memory_limit_bytes);
            runtime.set_max_stack_size(limits.stack_limit_bytes);
            let clock = Arc::clone(&shared);
            // A host function holds the lock only while no script code runs.
            runtime.set_interrupt_handler(Some(Box::new(move || {
                Instant::now() >= lock(&clock).deadline
            })));
            Context::full(&runtime)
        };
        let context = start().map_err(|error: rquickjs::Error| format!("sandbox: {error}"))?;
        context.with(|ctx| {
            let load = || {
                let functions = functions(&ctx, &shared, host, &limits)?;
                let nodes: Function<'_> = ctx.eval(include_str!("nodes.js"))?;
                let nodes: Object<'_> = nodes.call((functions.clone(),))?;
                let read_replace: Function<'_> = ctx.eval(include_str!("replace.js"))?;
                let api: Function<'_> = ctx.eval(include_str!("api.js"))?;
                let api: Object<'_> = api.call((functions, nodes, read_replace))?;
                let calls: Function<'_> = ctx.eval(include_str!("calls.js"))?;
                calls.call::<_, ()>((api,))?;
                let mut options = EvalOptions::default();
                options.filename = Some(SOURCE_NAME.to_owned());
                ctx.eval_with_options::<(), _>(source, options)
            };
            load().map_err(|error| describe(&ctx, error))
        })?;
        Ok(Self {
            context,
            shared,
            limits,
        })
    }

    /// Calls one action of `calls.js`, with a time budget of its own.
    pub fn call<A, R>(&self, action: &str, first: A, second: Option<&str>) -> Result<R, String>
    where
        A: for<'js> rquickjs::IntoJs<'js>,
        R: for<'js> FromJs<'js>,
    {
        lock(&self.shared).deadline = Instant::now() + self.limits.timeout;
        self.context.with(|ctx| {
            let call = ctx.globals().get::<_, Function<'_>>("__monoize_call");
            call.and_then(|call| call.call((action, first, second)))
                .map_err(|error| describe(&ctx, error))
        })
    }

    /// Lets the script work on `subject` during `work`, and hands back what it became.
    pub fn with_subject<T>(
        &self,
        subject: Subject,
        work: impl FnOnce(&Self) -> Result<T, String>,
    ) -> (Subject, Result<T, String>) {
        lock(&self.shared).subject = subject;
        let result = work(self);
        (std::mem::take(&mut lock(&self.shared).subject), result)
    }
}

/// The functions that `nodes.js` and `api.js` build the API from.
fn functions<'js>(
    ctx: &Ctx<'js>,
    shared: &Arc<Mutex<Shared>>,
    host: Host,
    limits: &SandboxLimits,
) -> rquickjs::Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    // Each one locks the subject, works on it, and turns an error into an exception.
    macro_rules! subject {
        ($name:literal, |$subject:ident $(, $arg:ident: $type:ty)*| $work:expr) => {{
            let shared = Arc::clone(shared);
            add(&object, $name, move |ctx: Ctx<'js> $(, $arg: $type)*| {
                let $subject = &mut lock(&shared).subject;
                $work.map_err(|error: String| Exception::throw_message(&ctx, &error))
            })?;
        }};
    }
    subject!("get", |s, path: String| s.get(&path));
    subject!("set", |s, path: String, value: String| s.set(&path, &value));
    subject!("remove", |s, path: String| s.remove(&path));
    subject!("nodes", |s| Ok(s.nodes()));
    subject!("insert", |s, at: usize, role: String, text: String| s
        .insert(at, role, text));
    subject!("role", |s, id: u32| s.role(id));
    subject!("setRole", |s, id: u32, role: String| s.set_role(id, role));
    subject!("removeNode", |s, id: u32| s.remove_node(id));
    subject!("text", |s, id: u32| s.text(id));
    subject!("setText", |s, id: u32, text: String| s.set_text(id, text));
    subject!("size", |s, id: u32| s.size(id));
    subject!("arguments", |s, id: u32| s.arguments(id));
    subject!("setArguments", |s, id: u32, text: String| s
        .set_arguments(id, text));
    subject!("tools", |s| Ok(s.tools()));
    subject!("addTool", |s, tool: String| s.add_tool(&tool));
    subject!("removeTool", |s, name: String| {
        s.remove_tool(&name);
        Ok(())
    });
    subject!("renameTool", |s, from: String, to: String| s
        .rename_tool(&from, &to));
    let subject = Arc::clone(shared);
    add(
        &object,
        "read",
        move |ctx: Ctx<'js>, id: u32, offset: f64, length: usize| {
            let bytes = lock(&subject).subject.read(id, offset as u64, length);
            let bytes = bytes.map_err(|error| Exception::throw_message(&ctx, &error))?;
            TypedArray::<u8>::new(ctx, bytes)
        },
    )?;
    let Host { script_id, http } = host;
    add(&object, "log", move |level: String, message: String| {
        super::host::log(&script_id, &level, &message);
    })?;
    let (shared, most_bytes) = (Arc::clone(shared), limits.fetch_max_bytes);
    add(&object, "fetch", move |ctx: Ctx<'js>, request: String| {
        let deadline = {
            let mut shared = lock(&shared);
            let left = shared.fetches_left.checked_sub(1);
            shared.fetches_left = left.ok_or_else(|| {
                Exception::throw_message(&ctx, "the script used up its calls of Monoize.fetch")
            })?;
            shared.deadline
        };
        let http = http.as_ref().ok_or_else(|| {
            Exception::throw_message(&ctx, "Monoize.fetch only works inside of a hook")
        })?;
        super::host::fetch(http, &request, deadline, most_bytes)
            .map_err(|error| Exception::throw_message(&ctx, &error))
    })?;
    Ok(object)
}

fn add<'js, P>(
    object: &Object<'js>,
    name: &str,
    function: impl IntoJsFunc<'js, P> + 'js,
) -> rquickjs::Result<()> {
    object.set(name, Function::new(object.ctx().clone(), function)?)
}

/// An error with the line of the script that caused it.
fn describe(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    if !matches!(error, rquickjs::Error::Exception) {
        return error.to_string();
    }
    let thrown = ctx.catch();
    let Some(exception) = thrown.as_exception() else {
        let text = ctx.json_stringify(thrown).ok().flatten();
        let text = text.and_then(|text| text.to_string().ok());
        return format!("threw {}", text.unwrap_or_default());
    };
    let message = exception.message().filter(|text| !text.is_empty());
    let message = message.unwrap_or_else(|| "unknown exception".to_owned());
    match exception.stack().as_deref().and_then(script_line) {
        Some(line) => crate::custom_transforms::frontmatter::at_line(line, message),
        None => message,
    }
}

/// The innermost line of the script in a stack trace, where a frame reads `transform.js:3:7`.
fn script_line(stack: &str) -> Option<usize> {
    let (_, rest) = stack.split_once(SOURCE_NAME)?;
    rest.strip_prefix(':')?.split(':').next()?.parse().ok()
}
