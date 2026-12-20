import datetime
import json
import shutil
import sqlite3

opt = {
    "dialect": "standard",
    "transport": "prefer_ws",
    "multiplex": True,
    "continuation": True,
    "auto_prefix": True,
    "min_warm_connections": 1,
}


def key(i):
    return f"sk-local-synthetic-user-{i:04d}-benchmark"


def channels():
    index = 0
    for provider, count in enumerate((3, 4, 1)):
        for channel in range(count):
            yield provider, channel, index
            index += 1


def policy(layout, ix):
    if layout == "exit":
        if ix < 4:
            return {"transport": "http"}
        return {
            "dialect": "codex",
            "transport": "prefer_ws",
            "multiplex": False,
            "continuation": True,
            "auto_prefix": True,
            "min_warm_connections": 0,
        }
    return {"transport": "http"} if ix == 7 else opt


def configure(where, on, database=None, overrides=None, layout="legacy"):
    where.mkdir(exist_ok=True, parents=True)
    media = (
        {
            "compress_input": {"default_format": "jpg", "alpha_format": "webp"},
            "compress_output": {"default_format": "jpegxl", "alpha_format": "jpegxl"},
        }
        if on
        else {}
    )
    overrides = overrides or {}
    opts = [
        'listen="127.0.0.1:8181"',
        "watch=false",
        *[f"{k}={json.dumps(v)}" for k, v in overrides.items()],
        "[inbound]",
        "api_keys=" + json.dumps([key(i) for i in range(64)]),
    ]
    for k, v in media.items():
        opts.extend(["[media_policy." + k + "]"] + [f'{a}="{b}"' for a, b in v.items()])
    sql = None
    if database:
        shutil.copyfile(database, where / "base.db")
        db = sqlite3.connect(where / "base.db")
        sql = db.execute
        now = datetime.datetime.now(datetime.UTC).isoformat()
        group = sql("select id from monoize_groups limit 1").fetchone()[0]
        saved = json.loads(
            sql(
                "SELECT value FROM system_settings WHERE key='runtime/local'"
            ).fetchone()[0]
        )
        saved.update(overrides)
        for k, v in [
            ("runtime/local", json.dumps(saved)),
            ("global_media_policy", json.dumps(media)),
            ("price_sync_auto_enabled", "false"),
            ("monoize_active_probe_interval_seconds", "86400"),
        ]:
            sql(
                "insert or replace into system_settings(key,value,updated_at) values(?,?,?)",
                (k, v, now),
            )
        for j in range(64):
            user = f"user-{j}"
            sql(
                "insert into users(id,username,password_hash,role,created_at,updated_at,balance_nano_usd) values(?,?,'disabled','user',?,?,?)",
                (user, user, now, now, "1000000000000000"),
            )
            sql("insert into user_groups(user_id,group_id) values(?,?)", (user, group))
            sql(
                "insert into api_keys(id,user_id,name,key_prefix,key,created_at,model_limits) values(?,?,?,'sk-local',?,?,'[]')",
                (user, user, user, key(j), now),
            )
        sql("update users set role='admin' where id='user-0'")
        sql(
            "insert into sessions(id,user_id,token,created_at,expires_at) values('bench','user-0',?,?,'2099-01-01T00:00:00Z')",
            (key(0), now),
        )
    for i, c, ix in channels():
        pr = f"p{i:02d}"
        ch = f"{pr}-c{c}"
        url = "http://127.0.0.1:8182/" + ch
        proto = "responses"
        selected = policy(layout, ix)
        model = f"gpt-5.4-{ix:02d}"
        ms = [model]
        if c == 0:
            opts.extend(["[[upstreams]]", 'id="' + pr + '"'])
            if sql:
                sql(
                    "insert into monoize_providers(id,name,created_at,updated_at,max_retries,circuit_breaker_enabled,group_ids,enabled) values(?,?,?,?,0,1,?,?)",
                    (pr, pr, now, now, json.dumps([group]), 1),
                )
        opts.extend(
            [
                "[[upstreams.channels]]",
                f'id="{ch}"',
                f'protocol="{proto}"',
                f'base_url="{url}"',
                'api_key="synthetic-test-key"',
                "weight=1",
                "models=" + json.dumps(ms),
            ]
        )
        if proto == "responses":
            opts.extend(
                [
                    "websocket_supported="
                    + json.dumps(selected["transport"] != "http"),
                    "[upstreams.channels.responses]",
                ]
                + [f"{k}={json.dumps(v)}" for k, v in selected.items()]
            )
        if sql:
            sql(
                """insert into monoize_channels(id,provider_id,name,provider_type,base_url,api_key,created_at,updated_at,websocket_supported,responses_json,enabled,weight) values(?,?,?,?,?,'synthetic-test-key',?,?,?,?,?,1)""",
                (
                    ch,
                    pr,
                    ch,
                    proto,
                    url,
                    now,
                    now,
                    int(selected["transport"] != "http"),
                    json.dumps(selected),
                    1,
                ),
            )
            for j, name in enumerate(ms):
                sql(
                    "insert into monoize_channel_models(id,channel_id,model_name,created_at) values(?,?,?,?)",
                    (ch + "-" + str(j), ch, name, now),
                )
                sql(
                    "insert or ignore into model_prices(model_id,billing_mode,input_usd_per_1m,output_usd_per_1m,source,updated_at) values(?,'per_token','1','2','manual',?)",
                    (name, now),
                )
    if sql:
        db.commit()
        db.close()
    (where / "lite.toml").write_text("\n".join(opts) + "\n")
