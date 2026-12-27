# Monoize Agent 回放

这套工具在本地运行一个网关容器和一个包含发压器与模拟上游的容器。两者共享独立的回环网络，使用测试密钥和临时 SQLite 数据库。压测期间没有公网出口，不向模型发请求。Go 构建和首次获取分词表、Docker 镜像需要联网。

## 快速开始

需要 Python 3.11+、uv、Go 1.23+、Docker 的 Linux 容器和匹配 Docker 主机架构的 Monoize Linux 可执行文件。macOS 用户可以使用 OrbStack。以下命令在套件目录下执行，`BIN` 指向自己构建的 Linux 文件。

```bash
export BIN=/absolute/path/to/linux/monoize
export WORK="$(mktemp -d)"
docker pull debian:bookworm-slim
uv run --no-project --with tiktoken python prepare.py --clients 32 --output "$WORK/data"
uv run --no-project python replay.py --binary "$BIN" --data "$WORK/data" \
  --machines S --modes serve lite --clients 4 32 --output "$WORK/results"
uv run --no-project python report.py "$WORK/results" --output "$WORK/report"
```

打开 `$WORK/report/index.html` 查看结果。汇总表在同目录的 `summary.csv`。再次跑同名场景时选择新的输出目录，避免覆盖旧结果。可以用 `report.py 首轮目录 --recheck 复测目录 --output 报告目录` 合并两轮结果。

## 负载与机器

- 混合负载按会话分配，50% Pi、25% QQ、25% 独立清洗。每路错峰发送，每分钟 6、7 或 8 次。默认按编号均匀错开，每个瞬间的请求数接近平均值。`--arrivals burst` 会让三档频率周期性撞在一起，瞬时压力最高约为平均值的三倍，用来看突发时的排队。用 `--qpm 7` 固定每路频率。每条会话串行等待响应，落后超过一个周期时计入漏发。漏发后恢复全量。
- 默认使用 Responses WebSocket 入站。三个 Provider 的渠道数为 3、4、1。两版都启用渠道熔断。前七条渠道启用 Standard Responses WebSocket、预热、复用、续接与自动前缀。最后一条走 Responses HTTP SSE。按会话与清洗轮次分配，目标 80% / 20%。报告记录的是上游实收比例。低样本、拒绝、降级都会造成偏差。
- 模拟上游等待 8 ms 后发送首事件，默认分 8 段、每段间隔 10 ms 返回文本。第一段文本之前会先发 `response.content_part.added`，与真实接口一致。等到有输出才放行的网关收到它就会放行，首包延迟不含第一段文本的 10 ms 间隔。Agent 回包为短模拟文本，后续输入保留采样时的助手输出和工具调用。用 `--chunks 1 --interval-ms 0` 对照 Agent 空输出和清洗单段回包。清洗任务不开续接，输入 30,000 token、输出 2,000 token，按 o200k_base 计算正文，协议开销另计。设置 `--clean-text` 可指定本地清洗语料。
- 线程号从首条文本开始固定，工具调用与返回值使用相同的编号。图片按会话和资源位置分配，重放旧前缀时保持原字节。准备阶段检查所有图片摘要的唯一性。
- 默认启用去程 JPEG、透明图 WebP、回程 JPEG XL，保留默认质量和体积判断。加 `--no-compress` 对照。混合负载的模拟上游返回文本或空输出，回程图片编码需用会返回图片的上游另行核对。
- `--settings settings.json` 可以同时设置两个版本的资源参数，例子为 `{"storage":"auto","memory_limit_bytes":805306368,"worker_threads":2}`。建议用新的结果目录标明每次覆盖。
- 机器规格按 Docker 配额设置。网关和发压端各用一组固定的核，互不争抢，结果 JSON 的 `cores` 记录了分法。宿主机至少要比所选规格多 2 个核，不够时会给出提示并共用全部核，这样测出的延迟含有争抢。内存不含额外交换额度。Docker 引擎不支持写层配额时用 `--no-storage-opt`。先用 `docker info` 核对虚拟机内存，容器配额不会增加宿主机的可用内存。

| 档位 | CPU | 内存 | 写层配额 | 模式 |
| --- | ---: | ---: | ---: | --- |
| XS | 1 | 512 MiB | 5 GiB | Lite |
| S | 2 | 2 GiB | 20 GiB | 两者 |
| M | 4 | 8 GiB | 40 GiB | 两者 |
| L | 6 | 12 GiB | 100 GiB | 两者 |
| XL | 12 | 32 GiB | 512 GiB | 两者 |

```bash
uv run --no-project --with tiktoken python prepare.py --clients 4096 --output "$WORK/all"
uv run --no-project python replay.py --binary "$BIN" --data "$WORK/all" \
  --case direct --clients 4096 --seconds 20 --output "$WORK/control"
uv run --no-project python replay.py --binary "$BIN" --data "$WORK/all" \
  --machines XS S M L XL --modes serve lite --clients 4 32 256 4096 --output "$WORK/matrix"
```

`direct` 绕过网关，测发压和模拟上游的开销。4、16、32、256、4096 路默认分别跑 60、30、40、30、30 秒。用 `--seconds` 覆盖。需要稳定容量时应延长窗口并重复跑，尤其 4 路时一分钟只有约 28 个样本。真实轨迹较短时会循环，回到开头强制全量。准备的客户端数应覆盖要跑的最大并发。

## 入口和出口

| 参数 | 下游客户端到 Monoize | Monoize 到模拟上游 |
| --- | --- | --- |
| `--layout legacy` | Responses WS | 80% Standard WS，20% HTTP SSE |
| `--layout entry` | 30% Codex WS 增量，70% HTTP SSE | 90% Standard WS，10% HTTP SSE |
| `--layout exit` | 90% Standard WS，10% HTTP SSE | 60% HTTP SSE，40% Codex WS 自动增量 |

Standard WS 采用预热、命名流复用和续接。出口模式客户端以密钥分组预连，每条物理连接最多承载 32 个会话。HTTP 每轮发完整输入。分流比例按会话分配，实际比例受会话频率、错误、回退和漏发影响。模拟上游支持多路并发，按客户端标记检查跨线程续接。先用相同的布局跑 `--case direct` 检查发压器余量。

## 导入及长轨迹

`prepare.py --trace 文件.jsonl.gz` 支持本地 JSONL 和 gzip 压缩文件。每行描述一个请求，按时间排序。`k` 为 Pi 或 QQ，`session` 是跨类型唯一的数字。用本轮和上轮输入相同的连续前导节点数作为 `prefix`，不使用上游缓存 token 计数。导入时必须同时提供两类轨迹，每类至少一条两轮以上的会话。

```json
{"k":"Pi","session":1,"previous":0,"prefix":0,"length":1,"tokens":12,"tail":[{"role":"user","content":"Inspect a log."}],"controls":{}}
{"k":"Pi","session":1,"previous":1,"prefix":1,"length":2,"tokens":28,"tail":[{"role":"user","content":"Summarize it."}],"controls":{}}
```

`tail` 是从变化点开始的原始 Responses 节点。输入缩短或改写会触发全量。只有连续追加且上一轮成功时，才发送 `previous_response_id` 和新增节点。导入前把图片 URL 替换成 `__BENCH_IMAGE_123456__`，数字是原 Base64 长度。缺失的长字符串使用 `{"truncated":true,"omitted_bytes":123}` 标明。默认的随机 PNG 只用于验证流程。按实际大小测试时，先用生成的 `requested.json` 准备图片，再指定 `--variants 目录` 和新的输出目录。文件名是十进制槽位号，无后缀，内容为 PNG 或 JPEG，建议将编号画入像素。使用私有数据时只将生成的汇总报告用于分享。

```bash
uv run --no-project python replay.py --binary "$BIN" --data "$WORK/all" \
  --case long --modes serve --machines M --qpm 8 --output "$WORK/long"
uv run --no-project --with tiktoken python prepare.py --screens 256 --output "$WORK/screens"
uv run --no-project python replay.py --binary "$BIN" --data "$WORK/screens" \
  --case long --modes serve --machines M --qpm 8 --output "$WORK/frames"
```

`long` 回放输入 token 峰值最大的单条轨迹。`--screens 32|128|256` 生成五轮截图场景，首轮发目标张数减二，第二和第四轮只发文字，第三和第五轮各加一张图。

## 读数

每次运行的 JSON 中有逐请求时刻、上游统计、失败分类和容器退出状态。时刻和延迟的原始单位是微秒。CSV 每约 300 ms 读取 RSS、cgroup、CPU、进程写入和 Prometheus 指标。采样峰值可能低于瞬时峰值，进程写入包含数据库、图片缓存和其他文件。内存中的缓存和工作字节只覆盖纳入预算的对象。

TTFB 从客户端开始写请求到收到首个应用消息，分位数只计算完整成功的请求。调度延迟另计，包含握手、构造、等待同一会话上一轮结束。成功率分母是计划次数，包含握手失败和漏发。成功 QPS 使用计划窗口和实际耗时中的较大者。若进入过载，结合错误、漏发和延迟一起看。


临时文件累计写入按直写、写入中超限、后台迁移分开计数。临时文件占用峰值由进程记录，采样读出，不含转换缓存与数据库。进程写入量与有效负载字节口径不同。进程被杀时最后一次采样可能漏掉末尾的变化。

图片复用率以压缩器的有效查询次数为分母，分子是内存成品、磁盘成品和沿用原图的命中数。上游收到的图片数还受增量转发影响。WS 索引申请失败总数包含构建输入前缀及保留续接元数据时的失败，也可能由共享内存预算不足引起。阶段耗时使用直方图累计时间除以计数。同一请求可能排队多次，各阶段分位数不可直接相加。
