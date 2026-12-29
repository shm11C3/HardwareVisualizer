//! UI strings in the two languages the PoC covers. Wording follows
//! `hardviz/frontend/src/lang/{en,ja}.json` wherever the existing app has the
//! same string.

use gpui::App;
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
  En,
  Ja,
}

impl Language {
  pub const ALL: [Self; 2] = [Self::En, Self::Ja];

  pub fn from_os() -> Self {
    match sys_locale::get_locale() {
      Some(locale) if locale.starts_with("ja") => Self::Ja,
      _ => Self::En,
    }
  }

  pub fn code(self) -> &'static str {
    match self {
      Self::En => "en",
      Self::Ja => "ja",
    }
  }

  pub fn native_name(self) -> &'static str {
    match self {
      Self::En => "English",
      Self::Ja => "日本語",
    }
  }
}

macro_rules! texts {
  ($($key:ident => $en:literal, $ja:literal;)*) => {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Text { $($key),* }

    impl Text {
      pub fn in_language(self, language: Language) -> &'static str {
        match (self, language) {
          $((Self::$key, Language::En) => $en, (Self::$key, Language::Ja) => $ja,)*
        }
      }
    }
  };
}

texts! {
  // Navigation
  Performance => "Performance", "パフォーマンス";
  SystemSpecifications => "System Specifications", "システム仕様";
  Insights => "Insights", "インサイト";
  Settings => "Settings", "設定";
  CollapseMenu => "Collapse menu", "メニューを折りたたむ";
  ExpandMenu => "Expand menu", "メニューを開く";

  // Shared
  Usage => "Usage", "使用率";
  Temperature => "Temp", "温度";
  Maximum => "Max", "最大";
  Memory => "Memory", "メモリ";
  Retry => "Try again", "再試行";
  Loading => "Loading...", "読み込み中...";
  Average => "Avg", "平均";
  Demo => "Demo data", "デモデータ";

  // Performance
  UsageGraph => "Usage graphs", "使用率グラフ";
  LastMinute => "Last 60 seconds", "直近 60 秒";
  LiveProcesses => "Live processes", "ライブプロセス";
  PerCoreUsage => "Per-core usage", "コア別使用率";
  Sensors => "Sensors", "センサー";
  CpuPower => "CPU power", "CPU 電力";
  GpuPower => "GPU power", "GPU 電力";
  AnePower => "ANE power", "ANE 電力";
  PackagePower => "Package power", "パッケージ電力";
  FanStopped => "Stopped", "停止中";
  FanInvalid => "Invalid reading", "無効な値";
  NoSensors => "No sensor readings are available.", "取得できるセンサー値がありません。";
  SensorServiceMissing => "Motherboard sensors need the HardwareVisualizer sensor service.", "マザーボードセンサーの取得には HardwareVisualizer のセンサーサービスが必要です。";
  PawnIoMissing => "Motherboard sensors need PawnIO.", "マザーボードセンサーの取得には PawnIO が必要です。";
  NoGpu => "No GPU is reporting readings.", "値を取得できる GPU がありません。";
  GpuStale => "This adapter is not reporting live readings.", "このアダプターは現在値を報告していません。";
  EstimatedTemperature => "Estimated from an ACPI thermal zone", "ACPI サーマルゾーンからの推定値";

  // Processes
  Name => "Name", "名前";
  Pid => "PID", "PID";
  CpuUsage => "CPU Usage", "CPU 使用率";
  GpuUsage => "GPU Usage", "GPU 使用率";
  MemoryUsage => "Memory Usage", "メモリ使用率";
  MemoryAmount => "Memory", "メモリ";
  AvgCpuUsage => "Avg CPU Usage", "平均 CPU 使用率";
  AvgGpuUsage => "Avg GPU Usage", "平均 GPU 使用率";
  AvgMemory => "Avg Memory Usage", "平均メモリ使用量";
  ExecutionTime => "Total Execution Time", "合計実行時間";
  SearchProcess => "Search by name or PID", "名前または PID で検索";
  NoMatchingProcess => "No matching process.", "一致するプロセスはありません。";
  ProcessesFailed => "Could not load the process list. Retrying automatically.", "プロセス一覧を読み込めませんでした。自動的に再試行します。";
  GpuUnavailableHint => "Unavailable or still measuring", "利用不可、または計測中";
  GpuTotalHint => "Total across all GPUs and engines; can exceed 100%", "全 GPU・全エンジンの合計です。100% を超えることがあります";

  // Insights
  History => "History", "履歴";
  Cooling => "Cooling", "冷却";
  CpuTemperature => "CPU Temperature", "CPU 温度";
  GpuTemperature => "GPU Temperature", "GPU 温度";
  GpuMemory => "Dedicated GPU Memory Usage", "専用 GPU メモリ使用量";
  ProcessHistory => "Process History", "プロセス履歴";
  Older => "Older", "前へ";
  Newer => "Newer", "次へ";
  BackToLatest => "Back to latest", "最新に戻る";
  DragToZoom => "Drag across a chart to narrow the period. The process table follows it.", "グラフをドラッグすると期間を絞り込めます。プロセス一覧も同じ期間になります。";
  NoDataForPeriod => "No data found for the selected period", "選択された期間のデータは見つかりませんでした";
  NoProcessData => "No process data found for the selected period", "選択された期間にプロセスデータが見つかりませんでした";
  LoadFailed => "Could not load the data.", "データを読み込めませんでした。";
  AlreadyRunning => "HardwareVisualizer (GPUI PoC) is already running with this data folder.", "HardwareVisualizer (GPUI PoC) は、このデータフォルダーですでに起動しています。";
  ArchiveUnavailable => "The history database could not be opened, so nothing is being recorded.", "履歴データベースを開けなかったため、記録していません。";
  RecordingOff => "Recording is off. Turn it on in Settings to keep history.", "記録はオフです。履歴を残すには設定でオンにしてください。";
  CoolingLoadFailed => "Failed to load the baseline comparison.", "ベースライン比較の取得に失敗しました。";
  CoolingNotComparable => "Not comparable — recent idle samples are insufficient.", "比較不能 — 直近のアイドルサンプルが不足しています";
  CoolingDisclaimer => "Room temperature, power plan, BIOS settings, or software changes can produce the same pattern. This alone cannot confirm component wear.", "室温・電源プラン・BIOS 設定・ソフトウェア構成の変化でも同じ傾向は生じます。この表示だけで部品の劣化を断定することはできません。";
  CoolingTimeline => "Daily CPU temperature", "日ごとの CPU 温度";
  CoolingNoTemperature => "No CPU temperature was recorded, so cooling cannot be observed on this PC.", "CPU 温度が記録されていないため、この PC では冷却の状態を確認できません。";
  CoolingNoDays => "Daily summaries appear after the first full day of recording.", "日ごとの集計は、記録を始めて丸 1 日が過ぎると表示されます。";
  Idle => "Idle", "アイドル";
  Baseline => "Baseline", "ベースライン";

  // Specifications
  CopySpecs => "Copy specs", "仕様をコピー";
  Copied => "Copied", "コピーしました";
  Vendor => "Vendor", "ベンダー";
  CoreCount => "Core Count", "コア数";
  ThreadCount => "Thread Count", "スレッド数";
  ClockSpeed => "Default Clock Speed", "標準クロック数";
  MemoryShared => "Memory Size (Shared)", "メモリ容量（共有）";
  MemoryDedicated => "Memory Size (Dedicated)", "メモリ容量（専用）";
  MemoryType => "Memory Type", "メモリタイプ";
  TotalMemory => "Total Memory", "合計メモリ";
  MemoryCount => "Memory Count", "メモリ枚数";
  MemoryClock => "Memory Clock", "メモリクロック数";
  Storage => "Storage", "ストレージ";
  StorageHealth => "Storage Health", "ストレージヘルス";
  StorageHealthNone => "No drive has a Storage Health Record yet.", "ストレージヘルスの記録はまだありません。";
  StorageHealthFailed => "Failed to fetch storage health data.", "ストレージの健康状態データの取得に失敗しました。";
  Motherboard => "Motherboard", "マザーボード";
  Manufacturer => "Manufacturer", "製造元";
  Product => "Product", "製品名";
  Version => "Version", "バージョン";
  SerialNumber => "Serial Number", "シリアル番号";
  BiosVendor => "BIOS Vendor", "BIOSベンダー";
  BiosVersion => "BIOS Version", "BIOSバージョン";
  BiosReleaseDate => "BIOS Release Date", "BIOSリリース日";
  Platform => "Platform", "プラットフォーム";
  OperatingSystem => "Operating system", "オペレーティングシステム";
  Architecture => "Architecture", "アーキテクチャ";
  Network => "Network", "ネットワーク";
  MacAddress => "MAC Address", "MAC アドレス";
  SubnetMask => "Subnet Mask", "サブネットマスク";
  Gateway => "Gateway", "ゲートウェイ";
  Ipv6 => "IPv6", "IPv6";
  LinkSpeed => "Link speed", "リンク速度";
  NotReported => "Not reported", "報告なし";
  InventoryFailed => "Could not load the hardware information.", "ハードウェア情報を読み込めませんでした。";
  NetworkFailed => "Could not load the network information.", "ネットワーク情報を読み込めませんでした。";
  NetworkUnavailable => "Network information is unavailable on this system.", "このシステムではネットワーク情報を利用できません。";
  HealthGood => "Good", "正常";
  HealthWarning => "Warning", "警告";
  HealthCritical => "Critical", "重大";
  HealthUnknown => "Unknown", "不明";
  RecordedOn => "Recorded", "記録日";
  RecordedTemperature => "Temp (recorded)", "温度（記録値）";
  Stale => "Stale", "古い";
  Wear => "Wear", "消耗率";
  Spare => "Spare", "予備領域";
  PowerOn => "Power-on", "電源投入";
  MediaErrors => "Media errors", "メディアエラー";
  Reallocated => "Reallocated", "代替済み";
  Pending => "Pending", "保留中";
  Uncorrectable => "Uncorrectable", "訂正不能";
  UnsafeShutdowns => "Unsafe shutdowns", "異常シャットダウン";

  // Settings
  General => "General", "一般";
  LanguageLabel => "Language", "言語";
  FollowSystem => "System Default", "システムの既定";
  ColorMode => "Color Mode", "カラーモード";
  Light => "Light", "ライト";
  Dark => "Dark", "ダーク";
  DarkPlus => "Dark+", "Dark+";
  TemperatureUnit => "Temperature Unit", "温度の単位";
  Celsius => "Celsius (°C)", "摂氏（℃）";
  Fahrenheit => "Fahrenheit (°F)", "華氏（℉）";
  RecordHistory => "Record history", "履歴を記録する";
  RecordHistoryHint => "Saves a one-minute summary for Insights. Takes effect immediately.", "インサイト用に 1 分ごとの集計を保存します。すぐに反映されます。";
  Retention => "Retention Period", "保持期間";
  RetentionHint => "Older history is deleted the next time the app starts.", "これより古い履歴は、次回の起動時に削除されます。";
  SettingWriteFailed => "Could not save this setting. The previous value was restored.", "この設定を保存できませんでした。以前の値に戻しました。";
  SettingsLoadFailed => "Could not read the settings file. Defaults are in use and nothing will be written to it.", "設定ファイルを読み込めませんでした。既定値で動作し、ファイルには書き込みません。";
  About => "About", "本ソフトウェアについて";
  AboutPoc => "Proof of concept of the HardwareVisualizer UI on GPUI. It keeps its own settings and history and never opens those of the installed app.", "HardwareVisualizer の UI を GPUI で作り直す検証版です。設定と履歴は独立しており、インストール済みアプリのデータは開きません。";
}

/// The string in the language currently chosen in Settings.
pub fn t(cx: &App, text: Text) -> &'static str {
  text.in_language(Settings::get(cx).language())
}

/// Pick between two formatted sentences whose word order differs.
pub fn pick<T>(cx: &App, en: T, ja: T) -> T {
  match Settings::get(cx).language() {
    Language::En => en,
    Language::Ja => ja,
  }
}
