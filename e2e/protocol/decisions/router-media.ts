import type { Plan } from "../examples";
import {
  aac,
  b64,
  clip,
  flac,
  jpeg,
  m4a,
  movies,
  mp3,
  ogg,
  paddedPNG,
  pdfURI,
  png,
  pngURI,
  uri,
  wave,
  webm,
} from "../fixtures/media";
import {
  decisionsPath,
  fail,
  gemini,
  heygen,
  jev,
  judgment,
  luna,
  noul,
  ok,
  routed,
  state,
} from "./router";

const tag = "dec.router.media";
const profiles = "dec.router.profiles";
const clef = "cloudflare/clef-omni";
const mercury = "inception/mercury-decide";
const azure = "microsoft/microsoft-decision-1.1";
const scale = "fixture/scaledown";
const image = (url: string) => ({ type: "image_url", image_url: { url } });
const url = (name: string) => "https://example.invalid/" + name;
const locality = image(url("pier.png"));
const panel = png(1, 320);
const picture = image(pngURI(panel));
const remote = (url: string) => ({ type: "video_url", video_url: { url } });
const film = remote(uri("video/mp4", clip));
const audio = (data: string, format = "wav") => ({
  type: "input_audio",
  input_audio: { data, format },
});
const sound = audio(wave());
const file = (file_data: string, filename?: string) => ({
  type: "file",
  file: { file_data, ...(filename ? { filename } : {}) },
});
const text = state;
const shared = (model: string, state: unknown) => ({
  model,
  state,
  questions: { closed: noul },
});
const rejection = (code = 400) =>
  fail("Unsupported request media or placement.", code);
function probe(
  name: string,
  model: string,
  state: unknown,
  status = 200,
  note?: string,
) {
  return routed(
    "media/" + name,
    tag + " " + profiles,
    shared(model, state),
    status === 200 ? ok(model) : rejection(status),
    decisionsPath,
    note,
  );
}
function* registry(): Plan {
  const example =
    "The model slug selects the named adapter on a fixture origin. No live model listing is implied.";
  for (const [name, model, max] of [
    ["Azure", azure, null],
    ["AzureOpenAI", "fixture/azure-openai", null],
    ["Baseten", "baseten/groundhog-1", 16],
    ["Cloudflare", clef, 4],
    ["DeepInfraSystemOne", "fixture/deepinfra", 4],
    ["GoogleAIStudio", gemini, null],
    ["HeyGen", heygen, 100],
    ["Inception", mercury, 16],
    ["Liquid", "liquid/d1.2-ultra", 8],
    ["Makora", "fixture/makora", 8],
    ["Morph", "fixture/morph", 16],
    ["OpenAI", luna, 128],
    ["NearAiSage", "fixture/near-ai-sage", 0],
    ["Parallel", "fixture/parallel-fast", 0],
    ["Perplexity", "perplexity/pplx-decider-v1.3", null],
    ["PrimeIntellect", "fixture/prime", 4],
    ["RespanSystemOne", "fixture/respan-system", null],
    ["ScaleDown", scale, 1],
    ["Subquadratic", "fixture/subquadratic", 16],
    ["TogetherTev", "fixture/together-tev", 0],
    ["TypeSafe", "fixture/typesafe-compatible", 0],
    ["TypeSafeFirstParty", jev, null],
  ] as const) {
    const root = "adapter/" + name + "/";
    const count = max || 1;
    const inputs = [text, ...Array(count).fill(picture)];
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(root + "top", model, inputs, max === 0 ? 400 : 200, example);
    if (max)
      // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
      // https://openrouter.ai/docs/guides/community/multimodal-decisions
      yield probe(
        root + "count",
        model,
        [...inputs, picture],
        model === mercury ? 422 : 400,
        example,
      );
    const nested = model === jev || model === azure;
    const q = {
      ...noul,
      instructions: ["Check this.", picture],
      criteria: { true: { sample: picture } },
    };
    // Sources checked 2026-12-18 · dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield routed(
      root + "nested",
      profiles,
      { model, state: { nested: picture }, questions: { closed: q } },
      nested ? ok(model) : rejection(),
      decisionsPath,
      example,
    );
    if (max !== 0) {
      const assets = { pic1: { format: "png", data_base64: panel } };
      // Sources checked 2026-12-18 · dec.router.profiles
      // https://openrouter.ai/docs/guides/community/multimodal-decisions
      yield routed(
        root + "bound",
        profiles,
        { ...shared(model, [state, "pic1"]), assets },
        ok(model),
        decisionsPath,
        example,
      );
      // Sources checked 2026-12-18 · dec.router.profiles
      // https://openrouter.ai/docs/guides/community/multimodal-decisions
      yield routed(
        root + "embedded",
        profiles,
        { ...shared(model, "Notice pic1."), assets },
        nested ? ok(model) : rejection(),
        decisionsPath,
        example,
      );
    }
  }
  yield* registryMediaNested();
  const respan = "fixture/respan";
  const span = {
    input: [{ role: "user", content: state }],
    output: { role: "assistant", content: "Suspended." },
  };
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("respan/span", respan, span);
  // Sources checked 2026-12-18 · dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield routed(
    "media/respan/form",
    profiles,
    {
      ...shared(respan, state),
      questions: { closed: { ...noul, instructions: [state] } },
    },
    rejection(),
  );
}

function* registryMediaNested(): Plan {
  for (const model of [jev, azure]) {
    for (const [key, q] of Object.entries({
      instructions: { ...noul, instructions: ["Check", picture] },
      criteria: { ...noul, criteria: { true: [picture] } },
    }))
      // Sources checked 2026-12-18 · dec.router.profiles
      // https://openrouter.ai/docs/guides/community/multimodal-decisions
      yield routed(
        "media/nested/" + model + "-" + key,
        profiles,
        { model, state, questions: { closed: q } },
        ok(model),
      );
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("url/" + model, model, [locality], 400);
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "minimum/" + model,
      model,
      [image(pngURI(png(5, 256, 320)))],
      model === jev ? 200 : 400,
      "The Router profile lists a 256-pixel lower side for Jev. The direct TypeSafe reference uses 280.",
    );
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "too-wide/" + model,
      model,
      [image(pngURI(png(5, 1569, 320)))],
      413,
    );
  }
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("mercury/remote", mercury, [locality], 422);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("mercury/invalid", mercury, [image(panel)], 422);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "mercury/body-16",
    mercury,
    [image(pngURI(paddedPNG(16_000_000)))],
    413,
  );
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "mercury/body-12",
    mercury,
    [image(pngURI(paddedPNG(12_000_000)))],
    422,
  );
  for (const model of [
    "liquid/d1",
    "liquid/d1-ultra",
    "liquid/d1.2",
    "liquid/d1.2-ultra",
  ]) {
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("liquid/" + model + "-patches", model, [
      image(pngURI(png(5, 3200, 3200))),
    ]);
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "liquid/" + model + "-over",
      model,
      [image(pngURI(png(5, 3201, 3200)))],
      400,
    );
  }
  const prism = "fixture/morph-prism";
  const ai = {
    type: "noul",
    instructions: "This text was written by an AI model.",
  };
  const one = { model: prism, state, questions: { generated: ai } };
  // Sources checked 2026-12-18 · dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield routed(
    "media/prism/one",
    profiles,
    one,
    ok(prism, { generated: judgment }),
  );
  // Sources checked 2026-12-18 · dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield routed(
    "media/prism/duplicate",
    profiles,
    { ...one, questions: { a: ai, b: ai } },
    rejection(),
  );
  // Sources checked 2026-12-18 · dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield routed(
    "media/prism/criteria",
    profiles,
    { ...one, questions: { a: { ...ai, criteria: { true: "Yes" } } } },
    rejection(),
  );
}

function* mixed(): Plan {
  const pdf = file(pdfURI, "north.pdf");
  const csv = file(uri("text/csv", b64("id,fee\nN27,2\n")));
  for (const model of [
    clef,
    gemini,
    "google/gemini-decision-2",
    heygen,
    "heygen/heygen-decision-1-turbo",
  ])
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("mixed/" + model, model, [text, sound, picture, film]);
  for (const [format, value] of Object.entries({
    wav: wave(),
    mp3,
    mpeg: mp3,
    m4a,
    mp4: m4a,
    aac,
    flac,
    ogg,
    webm,
  }))
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("audio/" + format, heygen, [audio(value, format)]);
  for (const model of [heygen, gemini, clef]) {
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "remote-video/" + model,
      model,
      [remote(url("sailing.mp4"))],
      model === clef ? 400 : 200,
    );
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "remote-audio/" + model,
      model,
      [audio(url("message.mp3"), "mp3")],
      model === heygen ? 200 : 400,
    );
  }
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("remote-image", heygen, [locality]);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "video-processing",
    clef,
    [{ ...film, video_url: { ...film.video_url, processing: { fps: 1 } } }],
    200,
    "The adapter may ignore processing controls internally. Keep the client's choice on the native wire.",
  );
  for (const [label, value] of Object.entries({
    audio: sound,
    video: film,
    file: pdf,
  }))
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("wrong-provider/" + label, jev, [text, value], 400);
  yield* mixedInvalid();
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("gemini-file", gemini, pdf);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("gemini-files", gemini, [
    text,
    pdf,
    csv,
    file(url("deck.pptx")),
    file(url("book.ods")),
  ]);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("scale-pdf", scale, [text, pdf]);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("scale-jpeg", scale, [file(uri("image/jpeg", jpeg))]);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("scale-extra", scale, [text, pdf, picture], 400);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("scale-url", scale, [file(url("note.pdf"))], 400);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("scale-csv", scale, [csv], 400);
  // Sources checked 2026-12-18 · dec.router.media
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield routed(
    "media/asset-position",
    tag,
    {
      ...shared(gemini, [file(pdfURI, "token-1")]),
      assets: { "token-1": { data_base64: panel, format: "png" } },
    },
    fail("Filename does not reference an asset."),
  );
}

function* mixedInvalid(): Plan {
  for (const [label, value] of Object.entries({
    audioPrefix: audio(uri("audio/wav", wave())),
    audioBad: audio(wave(), "bad"),
    videoRaw: remote(clip),
    fileRemote: file(url("opaque")),
    image: { type: "image_url", image_url: {} },
  }))
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe("invalid/" + label, gemini, [text, value], 400);
  for (const [name, model, max, item] of [
    ["clef-video", clef, 2, film],
    ["clef-audio", clef, 4, sound],
    ["heygen-audio", heygen, 10, sound],
    ["heygen-video", heygen, 10, film],
    ["microsoft-repeat", azure, 8, picture],
  ] as const)
    for (const n of [max, max + 1])
      // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
      // https://openrouter.ai/docs/guides/community/multimodal-decisions
      yield probe(
        "count/" + name + "-" + n,
        model,
        [text, ...Array(n).fill(item)],
        n === max ? 200 : 400,
      );
  for (const model of [clef, heygen])
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "duration/" + model,
      model,
      [remote(uri("video/mp4", movies.maximum))],
      400,
    );
  for (const model of ["cloudflare/clef", "cloudflare/clef-flash"]) {
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "workers-large/" + model,
      model,
      [text, image(pngURI(paddedPNG(405000)))],
      413,
    );
    // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
    // https://openrouter.ai/docs/guides/community/multimodal-decisions
    yield probe(
      "workers-text/" + model,
      model,
      ["ferry ".repeat(3600) + "North Pier."],
      200,
      "A server may only use a prefix. The provider must receive the entire submitted text.",
    );
  }
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "heygen-large",
    heygen,
    [image(pngURI(paddedPNG(5 * 1024 * 1024 + 1)))],
    400,
  );
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "clef-audio-duration",
    clef,
    [audio(wave(8000, 1, 301 * 8000))],
    400,
  );
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe(
    "clef-audio-size",
    clef,
    [audio(wave(48000, 2, 45 * 48000))],
    400,
  );
  const clipAtLimit = audio(wave(16000, 1, (8 * 1024 * 1024 - 44) / 2));
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("clef-audio-exact", clef, [clipAtLimit, clipAtLimit]);
  // Sources checked 2026-12-18 · dec.router.media dec.router.profiles
  // https://openrouter.ai/docs/guides/community/multimodal-decisions
  yield probe("clef-audio-total", clef, [clipAtLimit, clipAtLimit, sound], 400);
}
export function* routerMedia(): Plan {
  yield* registry();
  yield* mixed();
}
