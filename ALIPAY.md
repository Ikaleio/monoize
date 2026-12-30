# 支付宝电脑网站支付

公钥模式，RSA2，UTF-8，人民币。仅测试实例设置环境变量 MONOIZE_ALIPAY_SANDBOX=1。先在测试实例设置充值公网 HTTPS Origin，配置独立的 sandbox 渠道。生产环境仅配置 production 渠道，切勿在真实余额系统启用沙箱。两套密钥、应用及商户号须隔离。

支付管理新增支付宝，填写 environment、app_id、seller_id（收款商户 PID）、merchant_private_key（应用私钥）、platform_public_key（支付宝公钥）。使用 2048 位密钥。应用公钥上传支付宝。保护数据库和备份，禁止提交私钥。设置汇率和充值限额。

下单自动携带 notify_url。允许公网 POST /api/pay/notify/{payment_channel_id}，保留原始表单。同步跳转不入账。验签后使用现有充值事务比对订单、渠道、币种和金额。退款需人工对账。

运行 cargo test --lib recharge::alipay 后，在隔离沙箱支付一笔，核对订单和流水。重放原通知应返回 success 且余额不变。篡改金额应返回 failure。上线前再以生产小额实付核验。
