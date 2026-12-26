import type { Locale } from "./i18n";

export interface ConversionContent {
  title: string;
  text: string;
  clients: string;
  upstreams: string;
  caption: string;
  link: string;
}

export interface ChartContent {
  title: string;
  /** What the bars measure. */
  text: string;
  full: string;
  delta: string;
  firstRound: string;
  /** `{n}` is the number of rounds. */
  lastRound: string;
  caption: string;
  setup: string;
}

export interface HeroContent {
  /** Chinese and Japanese titles break only at spaces, punctuation, and zero-width spaces. */
  title: string;
  description: string;
  start: string;
  copy: string;
  conversion: ConversionContent;
  chart: ChartContent;
}

export interface ConsoleContent {
  title: string;
  text: string;
  play: string;
  pause: string;
  /** `id` names the recording in public/videos, or the screenshot when there is no video. */
  tasks: { id: string; video: boolean; title: string; text: string }[];
}

export interface NavContent {
  docs: string;
  clients: string;
  deploy: string;
  errors: string;
  releases: string;
}

export interface HomeContent {
  nav: NavContent;
  hero: HeroContent;
  console: ConsoleContent;
  /** `page` is the slug of the documentation page that explains the feature. */
  features: { page: string; title: string; text: string }[];
  contents: string;
}

export const homeContent: Record<Locale, HomeContent> = {
  en: {
    nav: {
      docs: "Docs",
      clients: "Clients",
      deploy: "Deployment",
      errors: "Errors",
      releases: "Releases",
    },
    hero: {
      title: "A low-maintenance AI gateway",
      description:
        "Monoize is a self-hosted AI API gateway for individuals and small teams. It converts between protocols, including reasoning and tool calls. It can continue a long chat instead of sending the whole history again. When one route fails before answering, it tries the next.",
      start: "Get started",
      copy: "Copy command",
      conversion: {
        title: "Protocol conversion",
        text: "Clients and upstreams can use different protocols",
        clients: "Clients",
        upstreams: "Upstreams",
        caption:
          "Any client on the left works with any upstream on the right. Reasoning, tool calls, and streaming are converted together.",
        link: "Supported endpoints",
      },
      chart: {
        title: "Automatic incremental requests",
        text: "Size of each request while Claude Code works through one task on GPT",
        full: "Full history",
        delta: "Incremental",
        firstRound: "Request 1",
        lastRound: "Request {n}",
        caption:
          "Measured with Claude Code reading a code repository, against a local stand-in for the upstream. The rest of each blue bar is mostly the tool list. Incremental requests need an upstream with Responses WebSocket, and for Claude Code a Monoize version newer than 2.0.0.",
        setup: "How to turn it on",
      },
    },
    console: {
      title: "Web dashboard",
      text: "See what each model and each key has cost, along with requests, tokens, and success rate.",
      play: "Play",
      pause: "Pause",
      tasks: [
        {
          id: "search",
          video: true,
          title: "Request log",
          text: "Search by user and status. Hovering a request ID lists the channels it tried and what each one returned.",
        },
        {
          id: "model",
          video: true,
          title: "Adding models",
          text: "Fetch the model list from the upstream, tick the ones you want, and save. Prices are synced every hour.",
        },
        {
          id: "group",
          video: true,
          title: "Groups and discounts",
          text: "Create a group with a multiplier and choose who can use it. Their requests are then billed at that rate.",
        },
        {
          id: "routes",
          video: false,
          title: "Routes",
          text: "One provider can hold several channels that share traffic by weight. A channel that keeps failing is taken out and comes back once it recovers.",
        },
      ],
    },
    features: [
      {
        page: "quirks",
        title: "Nonstandard upstreams",
        text: "Some image upstreams return the picture as base64 inside Markdown. Monoize extracts it and returns a standard image response. Other differences have switches, or you can write JavaScript.",
      },
      {
        page: "images",
        title: "Image compression",
        text: "Large images can be compressed before they are sent. With the default settings, a 2.4 MB PNG became about 320 KB.",
      },
      {
        page: "linking-gateways",
        title: "Linking two gateways",
        text: "Put one near the client and one near the upstream. History, tool lists, and images cross the link between them only once.",
      },
      {
        page: "recharge",
        title: "Payments and plans",
        text: "Users can top up through Stripe or EPay, or subscribe to plans with limits per time window.",
      },
      {
        page: "lite",
        title: "Lite",
        text: "For personal use, Monoize also runs from one TOML file, without a dashboard or a database.",
      },
      {
        page: "deploy",
        title: "Deployment",
        text: "A single executable. It uses SQLite by default and does not need Redis. PostgreSQL is supported for larger setups.",
      },
    ],
    contents: "Contents",
  },
  zh: {
    nav: {
      docs: "文档",
      clients: "接入客户端",
      deploy: "部署",
      errors: "常见报错",
      releases: "更新日志",
    },
    hero: {
      title: "省事的 AI 网关",
      description:
        "Monoize 是自己部署的 AI API 网关，给个人和小团队用。客户端和上游的协议不一样，它会自动转换，推理内容和工具调用也一起转。长对话可以接着上一轮发，不用每次重传历史。一条线路失败了，会自动试下一条。",
      start: "开始使用",
      copy: "复制命令",
      conversion: {
        title: "协议转换",
        text: "客户端和上游的协议可以不一样",
        clients: "客户端",
        upstreams: "上游",
        caption:
          "左边任意一种都能接到右边任意一种，思考过程、工具调用和流式输出会一起转换。",
        link: "支持的接口",
      },
      chart: {
        title: "自动增量续接",
        text: "Claude Code 用 GPT 完成同一个任务，每次请求的上传量",
        full: "整段发送",
        delta: "增量续接",
        firstRound: "第 1 次请求",
        lastRound: "第 {n} 次",
        caption:
          "用 Claude Code 读一个代码仓库测得，上游是本地模拟的。蓝柱里剩下的主要是工具列表。增量续接需要上游支持 Responses WebSocket，用 Claude Code 时还要 2.0.0 之后的 Monoize。",
        setup: "怎么打开",
      },
    },
    console: {
      title: "网页后台",
      text: "每个模型、每把密钥花了多少钱都能查到，请求数、Token 用量和成功率也在这里看。",
      play: "播放",
      pause: "暂停",
      tasks: [
        {
          id: "search",
          video: true,
          title: "查请求日志",
          text: "可以按用户和状态搜索。鼠标停在请求 ID 上，会列出这次请求试过的线路和上游返回的内容。",
        },
        {
          id: "model",
          video: true,
          title: "加模型",
          text: "从上游获取模型列表，勾上要用的，保存就行。价格每小时自动同步一次。",
        },
        {
          id: "group",
          video: true,
          title: "分组和折扣",
          text: "新建分组时填好倍率，选好谁能用，他们的请求就按这个倍率扣费。",
        },
        {
          id: "routes",
          video: false,
          title: "管理线路",
          text: "一个 Provider 里可以放多条线路，按权重分配请求。一直出错的线路会暂时移出，恢复后再接回来。",
        },
      ],
    },
    features: [
      {
        page: "quirks",
        title: "不标准的上游",
        text: "有些图片上游会把图片用 base64 放在 Markdown 里返回，Monoize 会取出来，按标准的图片格式返回。其他差异大多有开关，也可以自己写 JS 处理。",
      },
      {
        page: "images",
        title: "图片压缩",
        text: "大图可以先压小再发给上游。实测一张 2.4 MB 的 PNG，用默认设置压完约 320 KB。",
      },
      {
        page: "linking-gateways",
        title: "两台互联",
        text: "一台放在客户端旁边，一台放在上游旁边。对话历史、工具列表和图片在两台之间只传一次。",
      },
      {
        page: "recharge",
        title: "充值和套餐",
        text: "用户可以用 Stripe 或易支付充值，也可以订阅按时间段限额的套餐。",
      },
      {
        page: "lite",
        title: "Lite",
        text: "只给自己用的话，一个 TOML 文件就能跑，不用后台和数据库。",
      },
      {
        page: "deploy",
        title: "部署",
        text: "单个可执行文件，默认使用 SQLite，不需要 Redis。用户多了可以换成 PostgreSQL。",
      },
    ],
    contents: "目录",
  },
  "zh-TW": {
    nav: {
      docs: "文件",
      clients: "連接用戶端",
      deploy: "部署",
      errors: "常見錯誤",
      releases: "更新日誌",
    },
    hero: {
      title: "省事的 AI 閘道",
      description:
        "Monoize 是自己架設的 AI API 閘道，給個人和小團隊用。用戶端和上游的協定不一樣，它會自動轉換，推理內容和工具呼叫也一起轉。長對話可以接著上一輪傳，不用每次重傳歷史。一條線路失敗了，會自動試下一條。",
      start: "開始使用",
      copy: "複製指令",
      conversion: {
        title: "協定轉換",
        text: "用戶端和上游的協定可以不一樣",
        clients: "用戶端",
        upstreams: "上游",
        caption:
          "左邊任意一種都能接到右邊任意一種，思考過程、工具呼叫和串流輸出會一起轉換。",
        link: "支援的介面",
      },
      chart: {
        title: "自動增量續接",
        text: "Claude Code 用 GPT 完成同一個任務，每次請求的上傳量",
        full: "整段傳送",
        delta: "增量續接",
        firstRound: "第 1 次請求",
        lastRound: "第 {n} 次",
        caption:
          "用 Claude Code 讀一個程式碼儲存庫測得，上游是本機模擬的。藍柱裡剩下的主要是工具清單。增量續接需要上游支援 Responses WebSocket，用 Claude Code 時還要 2.0.0 之後的 Monoize。",
        setup: "如何開啟",
      },
    },
    console: {
      title: "網頁後台",
      text: "每個模型、每把金鑰花了多少錢都能查到，請求數、Token 用量和成功率也在這裡看。",
      play: "播放",
      pause: "暫停",
      tasks: [
        {
          id: "search",
          video: true,
          title: "查請求日誌",
          text: "可以按使用者和狀態搜尋。滑鼠停在請求 ID 上，會列出這次請求試過的線路和上游回傳的內容。",
        },
        {
          id: "model",
          video: true,
          title: "加模型",
          text: "從上游取得模型清單，勾選要用的，儲存就好。價格每小時自動同步一次。",
        },
        {
          id: "group",
          video: true,
          title: "分組和折扣",
          text: "新增分組時填好倍率，選好誰能用，他們的請求就按這個倍率扣費。",
        },
        {
          id: "routes",
          video: false,
          title: "管理線路",
          text: "一個 Provider 裡可以放多條線路，按權重分配請求。一直出錯的線路會暫時移出，恢復後再接回來。",
        },
      ],
    },
    features: [
      {
        page: "quirks",
        title: "不標準的上游",
        text: "有些圖片上游會把圖片用 base64 放在 Markdown 裡回傳，Monoize 會取出來，按標準的圖片格式回傳。其他差異大多有開關，也可以自己寫 JS 處理。",
      },
      {
        page: "images",
        title: "圖片壓縮",
        text: "大圖可以先壓小再傳給上游。實測一張 2.4 MB 的 PNG，用預設設定壓完約 320 KB。",
      },
      {
        page: "linking-gateways",
        title: "兩台互聯",
        text: "一台放在用戶端旁邊，一台放在上游旁邊。對話歷史、工具清單和圖片在兩台之間只傳一次。",
      },
      {
        page: "recharge",
        title: "儲值和方案",
        text: "使用者可以用 Stripe 或易支付儲值，也可以訂閱按時段限額的方案。",
      },
      {
        page: "lite",
        title: "Lite",
        text: "只給自己用的話，一個 TOML 檔案就能跑，不用後台和資料庫。",
      },
      {
        page: "deploy",
        title: "部署",
        text: "單一執行檔，預設使用 SQLite，不需要 Redis。使用者多了可以換成 PostgreSQL。",
      },
    ],
    contents: "目錄",
  },
  ja: {
    nav: {
      docs: "Docs",
      clients: "接続方法",
      deploy: "デプロイ",
      errors: "エラー",
      releases: "リリース",
    },
    hero: {
      title: "手間のかからない\u200b AI ゲートウェイ",
      description:
        "Monoize は、個人や小さなチームが自分で動かす AI API ゲートウェイです。クライアントと上流のプロトコルが違うときは、推論やツール呼び出しも含めて自動で変換します。長い会話は前回の続きから送ることができ、毎回すべての履歴を送り直す必要はありません。ある経路が失敗すると、次の経路を試します。",
      start: "はじめる",
      copy: "コマンドをコピー",
      conversion: {
        title: "プロトコル変換",
        text: "クライアントと上流のプロトコルが違っていても使えます",
        clients: "クライアント",
        upstreams: "上流",
        caption:
          "左のどれからでも、右のどれにでも接続できます。推論、ツール呼び出し、ストリーミングも一緒に変換します。",
        link: "対応している API",
      },
      chart: {
        title: "自動差分送信",
        text: "Claude Code が GPT で同じ作業をしたときの、リクエストごとの送信量",
        full: "全体を送信",
        delta: "差分を送信",
        firstRound: "1 回目",
        lastRound: "{n} 回目",
        caption:
          "Claude Code にコードリポジトリを読ませて測定しました。上流はローカルの模擬サーバーです。青い棒に残っているのは主にツールの一覧です。差分送信には、上流の Responses WebSocket 対応が必要です。Claude Code では、2.0.0 より新しい Monoize も必要です。",
        setup: "有効にする方法",
      },
    },
    console: {
      title: "管理画面",
      text: "モデルごと、キーごとの費用を確認できます。リクエスト数、トークン使用量、成功率もここで見られます。",
      play: "再生",
      pause: "一時停止",
      tasks: [
        {
          id: "search",
          video: true,
          title: "リクエストログ",
          text: "ユーザーと状態で検索できます。リクエスト ID にマウスを重ねると、試した経路と上流の返答が表示されます。",
        },
        {
          id: "model",
          video: true,
          title: "モデルの追加",
          text: "上流からモデルの一覧を取得し、使うものにチェックを入れて保存します。料金は 1 時間ごとに同期されます。",
        },
        {
          id: "group",
          video: true,
          title: "グループと割引",
          text: "グループを作るときに倍率と使える人を決めると、その人たちのリクエストはその倍率で課金されます。",
        },
        {
          id: "routes",
          video: false,
          title: "経路の管理",
          text: "一つの Provider に複数の経路を置き、重みに応じてリクエストを分けられます。失敗が続く経路は一時的に外れ、回復すると戻ります。",
        },
      ],
    },
    features: [
      {
        page: "quirks",
        title: "標準と違う上流",
        text: "画像を base64 で Markdown に埋め込んで返す上流があります。Monoize はそれを取り出し、標準の画像形式で返します。ほかの違いの多くには設定があり、JavaScript で処理することもできます。",
      },
      {
        page: "images",
        title: "画像の圧縮",
        text: "大きな画像は、小さくしてから上流に送れます。標準の設定で、2.4 MB の PNG が約 320 KB になりました。",
      },
      {
        page: "linking-gateways",
        title: "2 台の接続",
        text: "1 台をクライアントの近く、もう 1 台を上流の近くに置きます。履歴、ツールの一覧、画像は 2 台の間を一度しか通りません。",
      },
      {
        page: "recharge",
        title: "チャージとプラン",
        text: "Stripe や EPay でチャージできます。時間枠ごとに上限のあるプランも用意できます。",
      },
      {
        page: "lite",
        title: "Lite",
        text: "自分だけで使うなら、TOML ファイル一つで動きます。管理画面とデータベースは使いません。",
      },
      {
        page: "deploy",
        title: "デプロイ",
        text: "実行ファイルは一つです。標準では SQLite を使い、Redis は必要ありません。利用者が増えたら PostgreSQL に切り替えられます。",
      },
    ],
    contents: "目次",
  },
};
