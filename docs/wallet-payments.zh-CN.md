# 钱包充值与退款

在系统设置中填写「充值公网 Origin」，例如 `https://gateway.example.com`。在「支付管理」中配置渠道。汇率表示用户每充值 1 美元需要支付多少渠道货币。创建订单时锁定汇率、支付金额和币种。

## Stripe Checkout

1. 新增 Stripe 渠道，填写名称、汇率和 Secret Key，暂时留空 Webhook Secret。保存后渠道保持停用，编辑框会显示回调地址。
2. 在对应的 Stripe 测试或正式环境创建 [Webhook 端点](https://docs.stripe.com/webhooks)，复制上一步的地址。选择以下快照事件。
   - `checkout.session.completed`
   - `checkout.session.async_payment_succeeded`
   - `checkout.session.async_payment_failed`
   - `checkout.session.expired`
   - `refund.created`
   - `refund.updated`
   - `refund.failed`
3. 将该端点的签名密钥填入 Webhook Secret，启用并保存。切换环境时，API 密钥和端点密钥应当配套更换。已有渠道也需要订阅退款事件。

[Checkout 有效期](https://docs.stripe.com/api/checkout/sessions/create)允许 30 分钟到 24 小时。Monoize 将该渠道的有效期限制在 31 分钟到 24 小时，为下单留出一分钟余量。钱包和 Checkout 使用同一个截止时间。延迟支付可以在订单过期后到账。

## 彩虹易支付

V1 和 V2 均以人民币结算。网关地址填基础地址，不含末尾斜杠或下单接口路径。是否需要指定支付类型取决于商户平台。

| 渠道 | 凭据 | 支付入口 | 退款 |
| --- | --- | --- | --- |
| V1（`epay`） | 商户 ID、商户密钥 | `/submit.php` | 先在平台退款，再在后台确认 |
| V2（`epay_v2`） | 商户 ID、商户私钥、平台公钥 | `/api/pay/submit` | 通过 API 全额退款 |

V2 使用 HTTPS。密钥可粘贴 PEM 或 Base64。商户私钥用于签名，平台公钥用于验证通知和接口响应。服务器时钟需保持同步，时间戳允许前后偏差五分钟。请先确认平台支持[页面跳转](https://pay.lanfucai.com/doc/pay_submit.html)、[回调](https://pay.lanfucai.com/doc/pay_notify.html)、[查单](https://pay.lanfucai.com/doc/pay_query.html)、[退款](https://pay.lanfucai.com/doc/pay_refund.html)及[退款查询](https://pay.lanfucai.com/doc/pay_refundquery.html)，并在商户后台开启退款 API。

## 对账

浏览器回跳用于查看订单。入账由服务端验签后的支付通知触发。支付平台显示成功但钱包未到账时，核对商户订单号、平台交易号、币种和金额，再从平台重发通知。重复成功通知不会重复入账。

从 Monoize 发起自动退款时，先核对平台订单，再冻结原充值额度。冻结会降低钱包可用余额，余额可以为负。成功后冻结流水转为退款流水，失败或取消后新增一笔解冻流水。超时会保留「退款处理中」，主节点定期核对。若持续未决，请按商户退款单号核对平台记录，避免另行退款。对于没有平台退款单号且已超过 23 小时的请求，系统只查询，不再自动重新提交。

停用渠道会停止新下单，已有订单仍会接收回调。尚有待支付或退款中的订单时无法删除渠道。仍需接收延迟通知、核对退款或为旧订单办理退款的渠道应保留原凭据。
