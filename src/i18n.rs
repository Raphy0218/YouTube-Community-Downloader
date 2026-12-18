//! 言語対応（i18n）。
//!
//! 言語ファイルは `locales/<locale>.json`（キー → 文字列のJSON、例: `ja_jp.json`）。
//! 同梱版（assets/locales/）を埋め込み、exe隣の `locales/<locale>.json`
//! があればそちらを優先（上書きマージ）して読むので、ユーザーが編集できる。
//! キーが欠けた場合は en_us → キー名 の順でフォールバックし、落ちない。
//!
//! v5で48言語に対応。セレクタの並びは System language → 日本語 →
//! 以下おおむね総話者数の多い順。

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const LOCALE_JA: &str = "ja_jp";
pub const LOCALE_EN: &str = "en_us";

/// 対応ロケール1件分の情報。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocaleInfo {
    /// ロケールコード（例: "ja_jp"）。言語ファイル名にも使う。
    pub code: &'static str,
    /// その言語自身での表記（セレクタ表示用）。
    pub native_name: &'static str,
    /// 英語名（README・ヘルプ用）。
    pub english_name: &'static str,
}

/// 対応ロケール一覧。セレクタ表示順（先頭が日本語、以降は総話者数の多い順が目安）。
pub const SUPPORTED_LOCALES: &[LocaleInfo] = &[
    LocaleInfo {
        code: "ja_jp",
        native_name: "日本語",
        english_name: "Japanese",
    },
    LocaleInfo {
        code: "en_us",
        native_name: "English",
        english_name: "English",
    },
    LocaleInfo {
        code: "zh_cn",
        native_name: "简体中文",
        english_name: "Chinese (Simplified)",
    },
    LocaleInfo {
        code: "zh_tw",
        native_name: "繁體中文",
        english_name: "Chinese (Traditional)",
    },
    LocaleInfo {
        code: "hi_in",
        native_name: "हिन्दी",
        english_name: "Hindi",
    },
    LocaleInfo {
        code: "es_es",
        native_name: "Español",
        english_name: "Spanish",
    },
    LocaleInfo {
        code: "ar_sa",
        native_name: "العربية",
        english_name: "Arabic",
    },
    LocaleInfo {
        code: "fr_fr",
        native_name: "Français",
        english_name: "French",
    },
    LocaleInfo {
        code: "bn_bd",
        native_name: "বাংলা",
        english_name: "Bengali",
    },
    LocaleInfo {
        code: "pt_br",
        native_name: "Português (Brasil)",
        english_name: "Portuguese (Brazil)",
    },
    LocaleInfo {
        code: "ru_ru",
        native_name: "Русский",
        english_name: "Russian",
    },
    LocaleInfo {
        code: "ur_pk",
        native_name: "اردو",
        english_name: "Urdu",
    },
    LocaleInfo {
        code: "id_id",
        native_name: "Bahasa Indonesia",
        english_name: "Indonesian",
    },
    LocaleInfo {
        code: "de_de",
        native_name: "Deutsch",
        english_name: "German",
    },
    LocaleInfo {
        code: "mr_in",
        native_name: "मराठी",
        english_name: "Marathi",
    },
    LocaleInfo {
        code: "te_in",
        native_name: "తెలుగు",
        english_name: "Telugu",
    },
    LocaleInfo {
        code: "tr_tr",
        native_name: "Türkçe",
        english_name: "Turkish",
    },
    LocaleInfo {
        code: "ta_in",
        native_name: "தமிழ்",
        english_name: "Tamil",
    },
    LocaleInfo {
        code: "vi_vn",
        native_name: "Tiếng Việt",
        english_name: "Vietnamese",
    },
    LocaleInfo {
        code: "ko_kr",
        native_name: "한국어",
        english_name: "Korean",
    },
    LocaleInfo {
        code: "fa_ir",
        native_name: "فارسی",
        english_name: "Persian",
    },
    LocaleInfo {
        code: "ha_ng",
        native_name: "Hausa",
        english_name: "Hausa",
    },
    LocaleInfo {
        code: "sw_ke",
        native_name: "Kiswahili",
        english_name: "Swahili",
    },
    LocaleInfo {
        code: "fil_ph",
        native_name: "Filipino",
        english_name: "Filipino",
    },
    LocaleInfo {
        code: "it_it",
        native_name: "Italiano",
        english_name: "Italian",
    },
    LocaleInfo {
        code: "jv_id",
        native_name: "Basa Jawa",
        english_name: "Javanese",
    },
    LocaleInfo {
        code: "gu_in",
        native_name: "ગુજરાતી",
        english_name: "Gujarati",
    },
    LocaleInfo {
        code: "kn_in",
        native_name: "ಕನ್ನಡ",
        english_name: "Kannada",
    },
    LocaleInfo {
        code: "th_th",
        native_name: "ไทย",
        english_name: "Thai",
    },
    LocaleInfo {
        code: "am_et",
        native_name: "አማርኛ",
        english_name: "Amharic",
    },
    LocaleInfo {
        code: "ps_af",
        native_name: "پښتو",
        english_name: "Pashto",
    },
    LocaleInfo {
        code: "my_mm",
        native_name: "မြန်မာ",
        english_name: "Burmese",
    },
    LocaleInfo {
        code: "ml_in",
        native_name: "മലയാളം",
        english_name: "Malayalam",
    },
    LocaleInfo {
        code: "or_in",
        native_name: "ଓଡ଼ିଆ",
        english_name: "Odia",
    },
    LocaleInfo {
        code: "uk_ua",
        native_name: "Українська",
        english_name: "Ukrainian",
    },
    LocaleInfo {
        code: "su_id",
        native_name: "Basa Sunda",
        english_name: "Sundanese",
    },
    LocaleInfo {
        code: "ms_my",
        native_name: "Bahasa Melayu",
        english_name: "Malay",
    },
    LocaleInfo {
        code: "pl_pl",
        native_name: "Polski",
        english_name: "Polish",
    },
    LocaleInfo {
        code: "nl_nl",
        native_name: "Nederlands",
        english_name: "Dutch",
    },
    LocaleInfo {
        code: "ro_ro",
        native_name: "Română",
        english_name: "Romanian",
    },
    LocaleInfo {
        code: "el_gr",
        native_name: "Ελληνικά",
        english_name: "Greek",
    },
    LocaleInfo {
        code: "cs_cz",
        native_name: "Čeština",
        english_name: "Czech",
    },
    LocaleInfo {
        code: "hu_hu",
        native_name: "Magyar",
        english_name: "Hungarian",
    },
    LocaleInfo {
        code: "sv_se",
        native_name: "Svenska",
        english_name: "Swedish",
    },
    LocaleInfo {
        code: "he_il",
        native_name: "עברית",
        english_name: "Hebrew",
    },
    LocaleInfo {
        code: "da_dk",
        native_name: "Dansk",
        english_name: "Danish",
    },
    LocaleInfo {
        code: "fi_fi",
        native_name: "Suomi",
        english_name: "Finnish",
    },
    LocaleInfo {
        code: "nb_no",
        native_name: "Norsk bokmål",
        english_name: "Norwegian Bokmål",
    },
];

/// ロケールコードが対応済みか。
pub fn is_supported_locale(code: &str) -> bool {
    SUPPORTED_LOCALES.iter().any(|l| l.code == code)
}

/// ロケールコードから情報を引く。
pub fn locale_info(code: &str) -> Option<&'static LocaleInfo> {
    SUPPORTED_LOCALES.iter().find(|l| l.code == code)
}

fn embedded_text(locale: &str) -> &'static str {
    match locale {
        "ja_jp" => include_str!("../assets/locales/ja_jp.json"),
        "en_us" => include_str!("../assets/locales/en_us.json"),
        "zh_cn" => include_str!("../assets/locales/zh_cn.json"),
        "zh_tw" => include_str!("../assets/locales/zh_tw.json"),
        "hi_in" => include_str!("../assets/locales/hi_in.json"),
        "es_es" => include_str!("../assets/locales/es_es.json"),
        "ar_sa" => include_str!("../assets/locales/ar_sa.json"),
        "fr_fr" => include_str!("../assets/locales/fr_fr.json"),
        "bn_bd" => include_str!("../assets/locales/bn_bd.json"),
        "pt_br" => include_str!("../assets/locales/pt_br.json"),
        "ru_ru" => include_str!("../assets/locales/ru_ru.json"),
        "ur_pk" => include_str!("../assets/locales/ur_pk.json"),
        "id_id" => include_str!("../assets/locales/id_id.json"),
        "de_de" => include_str!("../assets/locales/de_de.json"),
        "mr_in" => include_str!("../assets/locales/mr_in.json"),
        "te_in" => include_str!("../assets/locales/te_in.json"),
        "tr_tr" => include_str!("../assets/locales/tr_tr.json"),
        "ta_in" => include_str!("../assets/locales/ta_in.json"),
        "vi_vn" => include_str!("../assets/locales/vi_vn.json"),
        "ko_kr" => include_str!("../assets/locales/ko_kr.json"),
        "fa_ir" => include_str!("../assets/locales/fa_ir.json"),
        "ha_ng" => include_str!("../assets/locales/ha_ng.json"),
        "sw_ke" => include_str!("../assets/locales/sw_ke.json"),
        "fil_ph" => include_str!("../assets/locales/fil_ph.json"),
        "it_it" => include_str!("../assets/locales/it_it.json"),
        "jv_id" => include_str!("../assets/locales/jv_id.json"),
        "gu_in" => include_str!("../assets/locales/gu_in.json"),
        "kn_in" => include_str!("../assets/locales/kn_in.json"),
        "th_th" => include_str!("../assets/locales/th_th.json"),
        "am_et" => include_str!("../assets/locales/am_et.json"),
        "ps_af" => include_str!("../assets/locales/ps_af.json"),
        "my_mm" => include_str!("../assets/locales/my_mm.json"),
        "ml_in" => include_str!("../assets/locales/ml_in.json"),
        "or_in" => include_str!("../assets/locales/or_in.json"),
        "uk_ua" => include_str!("../assets/locales/uk_ua.json"),
        "su_id" => include_str!("../assets/locales/su_id.json"),
        "ms_my" => include_str!("../assets/locales/ms_my.json"),
        "pl_pl" => include_str!("../assets/locales/pl_pl.json"),
        "nl_nl" => include_str!("../assets/locales/nl_nl.json"),
        "ro_ro" => include_str!("../assets/locales/ro_ro.json"),
        "el_gr" => include_str!("../assets/locales/el_gr.json"),
        "cs_cz" => include_str!("../assets/locales/cs_cz.json"),
        "hu_hu" => include_str!("../assets/locales/hu_hu.json"),
        "sv_se" => include_str!("../assets/locales/sv_se.json"),
        "he_il" => include_str!("../assets/locales/he_il.json"),
        "da_dk" => include_str!("../assets/locales/da_dk.json"),
        "fi_fi" => include_str!("../assets/locales/fi_fi.json"),
        "nb_no" => include_str!("../assets/locales/nb_no.json"),
        _ => include_str!("../assets/locales/en_us.json"),
    }
}

/// GUIの言語設定。state.json に文字列で保存される
/// （"system" またはロケールコード。v4以前の "ja_jp"/"en_us" もそのまま読める）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LanguageSetting {
    /// OSの表示言語に従う（既定）
    #[default]
    System,
    /// 明示指定されたロケール（SUPPORTED_LOCALES の code）
    Locale(&'static str),
}

impl LanguageSetting {
    /// セレクタ表示順の全選択肢（System language → 日本語 → 話者数順）。
    pub fn all_options() -> impl Iterator<Item = LanguageSetting> {
        std::iter::once(LanguageSetting::System).chain(
            SUPPORTED_LOCALES
                .iter()
                .map(|l| LanguageSetting::Locale(l.code)),
        )
    }

    /// CLI `--lang` 等の文字列から解釈する。
    /// "system" / ロケールコード（ja_jp, ja-JP）/ 言語サブタグのみ（ja, zh, ko…）/
    /// "japanese" / "english" に対応。未対応は None。
    pub fn parse(s: &str) -> Option<Self> {
        let norm = s.trim().to_ascii_lowercase().replace('-', "_");
        match norm.as_str() {
            "system" => return Some(Self::System),
            "japanese" => return Some(Self::Locale(LOCALE_JA)),
            "english" => return Some(Self::Locale(LOCALE_EN)),
            _ => {}
        }
        if let Some(info) = locale_info(&norm) {
            return Some(Self::Locale(info.code));
        }
        // 言語サブタグのみ・別名はロケール名マッピングで解決する。
        // ただし未対応言語（例: "xx"）は en_us に化けさせず None にする。
        let mapped = map_locale_name(&norm);
        if mapped != LOCALE_EN || norm.starts_with("en") {
            return Some(Self::Locale(mapped));
        }
        None
    }

    /// 実際に使うロケール名（"ja_jp" 等）を決める。
    pub fn resolve_locale(self) -> &'static str {
        match self {
            Self::Locale(code) => code,
            Self::System => map_locale_name(&detect_system_locale()),
        }
    }

    /// 保存用文字列（"system" またはロケールコード）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Locale(code) => code,
        }
    }
}

impl Serialize for LanguageSetting {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LanguageSetting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        // 未知の値は System にフォールバック（state.json全体を壊さない）
        Ok(LanguageSetting::parse(&s).unwrap_or_default())
    }
}

/// OSのロケール名（例: "ja-JP", "zh-Hans-CN", "pt-BR", "ja_JP.UTF-8"）を
/// 対応ロケールにマッピングする。未対応言語は en_us。
pub fn map_locale_name(name: &str) -> &'static str {
    let lower = name.trim().to_ascii_lowercase();
    // ".UTF-8" 等の修飾を落とす
    let base = lower.split('.').next().unwrap_or("");
    let norm = base.replace('_', "-");
    let mut parts = norm.split('-');
    let lang = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();

    // 文字体系・地域で分岐するもの
    match lang {
        "zh" => {
            // 繁体字: zh-Hant / zh-TW / zh-HK / zh-MO、それ以外（簡体字）は zh_cn
            if rest
                .iter()
                .any(|p| matches!(*p, "hant" | "tw" | "hk" | "mo"))
            {
                return "zh_tw";
            }
            return "zh_cn";
        }
        // 別名・旧コード
        "fil" | "tl" => return "fil_ph",
        "nb" | "nn" | "no" => return "nb_no",
        "he" | "iw" => return "he_il",
        "id" | "in" => return "id_id",
        "or" | "od" => return "or_in",
        "jw" => return "jv_id",
        _ => {}
    }
    // 言語サブタグが一致する対応ロケール（先勝ち。es→es_es, pt→pt_br, fr→fr_fr 等）
    for info in SUPPORTED_LOCALES {
        if info.code.split('_').next() == Some(lang) {
            return info.code;
        }
    }
    LOCALE_EN
}

/// OSの表示言語ロケール名を取得する。
/// Windows: GetUserDefaultLocaleName（例: "ja-JP"）。
/// それ以外 / 取得失敗時: LC_ALL → LC_MESSAGES → LANG 環境変数。
/// どちらも取れなければ空文字（→ en_us フォールバック）。
pub fn detect_system_locale() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Some(name) = windows_user_locale_name() {
            if !name.trim().is_empty() {
                return name;
            }
        }
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return v;
            }
        }
    }
    String::new()
}

#[cfg(target_os = "windows")]
fn windows_user_locale_name() -> Option<String> {
    // kernel32 の GetUserDefaultLocaleName を直接呼ぶ（追加依存なし）。
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
    }
    // LOCALE_NAME_MAX_LENGTH = 85
    let mut buf = [0u16; 85];
    let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 1 {
        return None;
    }
    // len は終端NULを含む文字数
    Some(String::from_utf16_lossy(&buf[..(len as usize - 1)]))
}

/// exe隣の言語ファイル置き場（<exeのフォルダ>/locales/）。
fn external_locales_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("locales")))
}

/// JSON文字列（キー→文字列のオブジェクト）をパースする。
/// 文字列でない値は無視する。壊れていれば空マップ。
pub fn parse_locale_json(text: &str) -> HashMap<String, String> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
    else {
        return HashMap::new();
    };
    let Some(obj) = value.as_object() else {
        return HashMap::new();
    };
    obj.iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
        .collect()
}

fn embedded_map(locale: &str) -> HashMap<String, String> {
    parse_locale_json(embedded_text(locale))
}

fn external_map(dir: Option<&Path>, locale: &str) -> HashMap<String, String> {
    let Some(dir) = dir else {
        return HashMap::new();
    };
    let path = dir.join(format!("{locale}.json"));
    match std::fs::read_to_string(&path) {
        Ok(text) => parse_locale_json(&text),
        Err(_) => HashMap::new(),
    }
}

/// 翻訳テーブル。現在のロケール＋フォールバック（en_us）。
#[derive(Debug, Clone)]
pub struct Translations {
    locale: String,
    map: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

impl Translations {
    /// 設定から読み込む（exe隣 locales/ があれば優先）。
    pub fn load(setting: LanguageSetting) -> Self {
        let locale = setting.resolve_locale();
        Self::load_locale(locale, external_locales_dir().as_deref())
    }

    /// ロケール名と外部言語フォルダ（任意）を指定して読み込む。
    /// マージ順: 同梱en_us ← 外部en_us（フォールバック側）、
    /// 同梱<locale> ← 外部<locale>（現在側）。外部が同梱を上書きする。
    pub fn load_locale(locale: &str, external_dir: Option<&Path>) -> Self {
        let mut fallback = embedded_map(LOCALE_EN);
        fallback.extend(external_map(external_dir, LOCALE_EN));
        let mut map = embedded_map(locale);
        map.extend(external_map(external_dir, locale));
        Self {
            locale: locale.to_string(),
            map,
            fallback,
        }
    }

    /// テスト用: マップを直接渡す。
    #[cfg(test)]
    fn from_maps(
        locale: &str,
        map: HashMap<String, String>,
        fallback: HashMap<String, String>,
    ) -> Self {
        Self {
            locale: locale.to_string(),
            map,
            fallback,
        }
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// キーを翻訳する。無ければ en_us、それも無ければキー名そのもの。
    pub fn t(&self, key: &str) -> String {
        if let Some(s) = self.map.get(key) {
            return s.clone();
        }
        if let Some(s) = self.fallback.get(key) {
            return s.clone();
        }
        key.to_string()
    }

    /// `{name}` プレースホルダを置換して翻訳する。
    pub fn tf(&self, key: &str, args: &[(&str, String)]) -> String {
        let mut s = self.t(key);
        for (name, value) in args {
            s = s.replace(&format!("{{{name}}}"), value);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn locale_name_mapping() {
        // 基本
        assert_eq!(map_locale_name("ja-JP"), "ja_jp");
        assert_eq!(map_locale_name("ja_JP.UTF-8"), "ja_jp");
        assert_eq!(map_locale_name("en-US"), "en_us");
        assert_eq!(map_locale_name("en_GB.UTF-8"), "en_us");
        assert_eq!(map_locale_name(""), "en_us");
        assert_eq!(map_locale_name("C"), "en_us");
        assert_eq!(map_locale_name("xx-YY"), "en_us");
        // 中国語（簡体字・繁体字）
        assert_eq!(map_locale_name("zh-CN"), "zh_cn");
        assert_eq!(map_locale_name("zh-Hans"), "zh_cn");
        assert_eq!(map_locale_name("zh-Hans-CN"), "zh_cn");
        assert_eq!(map_locale_name("zh-SG"), "zh_cn");
        assert_eq!(map_locale_name("zh-TW"), "zh_tw");
        assert_eq!(map_locale_name("zh-Hant"), "zh_tw");
        assert_eq!(map_locale_name("zh-Hant-TW"), "zh_tw");
        assert_eq!(map_locale_name("zh-HK"), "zh_tw");
        // 必須追加言語
        assert_eq!(map_locale_name("ko-KR"), "ko_kr");
        assert_eq!(map_locale_name("fr-FR"), "fr_fr");
        assert_eq!(map_locale_name("fr-CA"), "fr_fr");
        assert_eq!(map_locale_name("de-DE"), "de_de");
        assert_eq!(map_locale_name("es-ES"), "es_es");
        assert_eq!(map_locale_name("es-MX"), "es_es");
        assert_eq!(map_locale_name("pt-BR"), "pt_br");
        assert_eq!(map_locale_name("pt-PT"), "pt_br");
        assert_eq!(map_locale_name("it-IT"), "it_it");
        assert_eq!(map_locale_name("ru-RU"), "ru_ru");
        assert_eq!(map_locale_name("ar-SA"), "ar_sa");
        assert_eq!(map_locale_name("ar-EG"), "ar_sa");
        assert_eq!(map_locale_name("hi-IN"), "hi_in");
        assert_eq!(map_locale_name("id-ID"), "id_id");
        assert_eq!(map_locale_name("in-ID"), "id_id");
        assert_eq!(map_locale_name("tr-TR"), "tr_tr");
        assert_eq!(map_locale_name("vi-VN"), "vi_vn");
        assert_eq!(map_locale_name("th-TH"), "th_th");
        // 追加30言語前後
        assert_eq!(map_locale_name("bn-BD"), "bn_bd");
        assert_eq!(map_locale_name("bn-IN"), "bn_bd");
        assert_eq!(map_locale_name("ur-PK"), "ur_pk");
        assert_eq!(map_locale_name("mr-IN"), "mr_in");
        assert_eq!(map_locale_name("te-IN"), "te_in");
        assert_eq!(map_locale_name("ta-IN"), "ta_in");
        assert_eq!(map_locale_name("fil-PH"), "fil_ph");
        assert_eq!(map_locale_name("tl-PH"), "fil_ph");
        assert_eq!(map_locale_name("fa-IR"), "fa_ir");
        assert_eq!(map_locale_name("ha-NG"), "ha_ng");
        assert_eq!(map_locale_name("sw-KE"), "sw_ke");
        assert_eq!(map_locale_name("jv-ID"), "jv_id");
        assert_eq!(map_locale_name("jw-ID"), "jv_id");
        assert_eq!(map_locale_name("gu-IN"), "gu_in");
        assert_eq!(map_locale_name("kn-IN"), "kn_in");
        assert_eq!(map_locale_name("am-ET"), "am_et");
        assert_eq!(map_locale_name("my-MM"), "my_mm");
        assert_eq!(map_locale_name("ps-AF"), "ps_af");
        assert_eq!(map_locale_name("ml-IN"), "ml_in");
        assert_eq!(map_locale_name("or-IN"), "or_in");
        assert_eq!(map_locale_name("uk-UA"), "uk_ua");
        assert_eq!(map_locale_name("su-ID"), "su_id");
        assert_eq!(map_locale_name("pl-PL"), "pl_pl");
        assert_eq!(map_locale_name("nl-NL"), "nl_nl");
        assert_eq!(map_locale_name("ro-RO"), "ro_ro");
        assert_eq!(map_locale_name("el-GR"), "el_gr");
        assert_eq!(map_locale_name("cs-CZ"), "cs_cz");
        assert_eq!(map_locale_name("hu-HU"), "hu_hu");
        assert_eq!(map_locale_name("sv-SE"), "sv_se");
        assert_eq!(map_locale_name("da-DK"), "da_dk");
        assert_eq!(map_locale_name("fi-FI"), "fi_fi");
        assert_eq!(map_locale_name("nb-NO"), "nb_no");
        assert_eq!(map_locale_name("nn-NO"), "nb_no");
        assert_eq!(map_locale_name("no-NO"), "nb_no");
        assert_eq!(map_locale_name("he-IL"), "he_il");
        assert_eq!(map_locale_name("iw-IL"), "he_il");
        assert_eq!(map_locale_name("ms-MY"), "ms_my");
    }

    #[test]
    fn language_setting_parse_and_resolve() {
        assert_eq!(
            LanguageSetting::parse("system"),
            Some(LanguageSetting::System)
        );
        assert_eq!(
            LanguageSetting::parse("ja_jp"),
            Some(LanguageSetting::Locale("ja_jp"))
        );
        assert_eq!(
            LanguageSetting::parse("en_us"),
            Some(LanguageSetting::Locale("en_us"))
        );
        assert_eq!(
            LanguageSetting::parse("zh-TW"),
            Some(LanguageSetting::Locale("zh_tw"))
        );
        assert_eq!(
            LanguageSetting::parse("ko"),
            Some(LanguageSetting::Locale("ko_kr"))
        );
        assert_eq!(
            LanguageSetting::parse("fr"),
            Some(LanguageSetting::Locale("fr_fr"))
        );
        assert_eq!(LanguageSetting::parse("xx"), None);
        assert_eq!(LanguageSetting::parse("klingon"), None);
        assert_eq!(LanguageSetting::Locale("ja_jp").resolve_locale(), "ja_jp");
        assert_eq!(LanguageSetting::Locale("ar_sa").resolve_locale(), "ar_sa");
        // System は必ず対応ロケールのどれかになる
        assert!(is_supported_locale(
            LanguageSetting::System.resolve_locale()
        ));
        // state.json への保存形式（v4以前と互換）
        assert_eq!(
            serde_json::to_string(&LanguageSetting::System).unwrap(),
            "\"system\""
        );
        assert_eq!(
            serde_json::to_string(&LanguageSetting::Locale("ja_jp")).unwrap(),
            "\"ja_jp\""
        );
        assert_eq!(
            serde_json::from_str::<LanguageSetting>("\"ja_jp\"").unwrap(),
            LanguageSetting::Locale("ja_jp")
        );
        assert_eq!(
            serde_json::from_str::<LanguageSetting>("\"th_th\"").unwrap(),
            LanguageSetting::Locale("th_th")
        );
        // 未知の値は System にフォールバック
        assert_eq!(
            serde_json::from_str::<LanguageSetting>("\"xx_xx\"").unwrap(),
            LanguageSetting::System
        );
    }

    #[test]
    fn selector_order_system_then_japanese() {
        let opts: Vec<LanguageSetting> = LanguageSetting::all_options().collect();
        assert_eq!(opts.len(), SUPPORTED_LOCALES.len() + 1);
        assert_eq!(opts[0], LanguageSetting::System);
        assert_eq!(opts[1], LanguageSetting::Locale("ja_jp"));
        assert_eq!(SUPPORTED_LOCALES[0].code, "ja_jp");
        // ロケールコードに重複が無い
        let codes: HashSet<&str> = SUPPORTED_LOCALES.iter().map(|l| l.code).collect();
        assert_eq!(codes.len(), SUPPORTED_LOCALES.len());
        assert!(SUPPORTED_LOCALES.len() >= 45);
    }

    fn placeholders(s: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(start) = rest.find('{') {
            let Some(end) = rest[start..].find('}') else {
                break;
            };
            out.push(rest[start..=start + end].to_string());
            rest = &rest[start + end + 1..];
        }
        out.sort();
        out
    }

    #[test]
    fn all_embedded_locales_have_same_keys_and_placeholders() {
        let en = embedded_map(LOCALE_EN);
        assert!(!en.is_empty());
        let en_keys: HashSet<&String> = en.keys().collect();
        for info in SUPPORTED_LOCALES {
            let map = embedded_map(info.code);
            let keys: HashSet<&String> = map.keys().collect();
            assert_eq!(keys, en_keys, "キー集合不一致: {}", info.code);
            for (key, value) in &map {
                assert!(!value.trim().is_empty(), "空の翻訳: {} / {key}", info.code);
                assert_eq!(
                    placeholders(value),
                    placeholders(&en[key]),
                    "プレースホルダ不一致: {} / {key}",
                    info.code
                );
            }
        }
    }

    #[test]
    fn parse_locale_json_ignores_garbage() {
        assert!(parse_locale_json("not json").is_empty());
        assert!(parse_locale_json("[1,2]").is_empty());
        let m = parse_locale_json(r#"{"a": "あ", "b": 3, "c": null}"#);
        assert_eq!(m.len(), 1);
        assert_eq!(m["a"], "あ");
    }

    #[test]
    fn missing_key_falls_back_to_en_then_key() {
        let mut map = HashMap::new();
        map.insert("hello".to_string(), "こんにちは".to_string());
        let mut fallback = HashMap::new();
        fallback.insert("hello".to_string(), "Hello".to_string());
        fallback.insert("only_en".to_string(), "Only English".to_string());
        let tr = Translations::from_maps("ja_jp", map, fallback);
        assert_eq!(tr.t("hello"), "こんにちは");
        assert_eq!(tr.t("only_en"), "Only English");
        assert_eq!(tr.t("no.such.key"), "no.such.key");
    }

    #[test]
    fn placeholder_replacement() {
        let tr = Translations::load_locale("ja_jp", None);
        let s = tr.tf(
            "unfinished.banner",
            &[
                ("channel", "@YouTube".to_string()),
                ("remaining", "2".to_string()),
            ],
        );
        assert_eq!(s, "未完了ジョブ: @YouTube（残り2チャンネル）");
        let tr_en = Translations::load_locale("en_us", None);
        assert_eq!(tr_en.t("button.resume"), "Resume");
        assert_eq!(tr.t("button.resume"), "続きから再開");
    }

    #[test]
    fn external_locale_file_overrides_embedded() {
        let dir = std::env::temp_dir().join(format!("ycd-i18n-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("ja_jp.json"),
            r#"{"button.resume": "カスタム再開"}"#,
        )
        .unwrap();
        let tr = Translations::load_locale("ja_jp", Some(&dir));
        assert_eq!(tr.t("button.resume"), "カスタム再開");
        assert_eq!(tr.t("button.discard"), "破棄");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
