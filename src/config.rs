use std::path::PathBuf;

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

pub const HOTKEY_DEFAULT_MODS: u32 = MOD_CONTROL | MOD_ALT;
pub const HOTKEY_DEFAULT_VK: u32 = b'Q' as u32;

pub const PROVIDERS: &[(&str, &str)] = &[
    ("mymemory", "MyMemory 免费翻译（推荐）"),
    ("openai", "OpenAI 兼容接口（需 API Key）"),
];

pub const TARGETS: &[(&str, &str)] = &[
    ("zh-Hans", "简体中文"),
    ("zh-Hant", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("es", "Español"),
    ("ru", "Русский"),
];

#[derive(Clone, Debug)]
pub struct Config {
    pub hotkey_mods: u32,
    pub hotkey_vk: u32,
    pub provider: String,
    pub api_base: String,
    pub model: String,
    pub api_key: String,
    pub target_lang: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            hotkey_mods: HOTKEY_DEFAULT_MODS,
            hotkey_vk: HOTKEY_DEFAULT_VK,
            provider: "mymemory".to_string(),
            api_base: "https://api.deepseek.com".to_string(),
            model: "deepseek-chat".to_string(),
            api_key: String::new(),
            target_lang: "zh-Hans".to_string(),
        }
    }
}

pub fn target_display(code: &str) -> String {
    for (c, name) in TARGETS {
        if *c == code {
            return name.to_string();
        }
    }
    code.to_string()
}

pub fn target_prompt_name(code: &str) -> &'static str {
    match code {
        "zh-Hans" => "Simplified Chinese",
        "zh-Hant" => "Traditional Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "fr" => "French",
        "de" => "German",
        "es" => "Spanish",
        "ru" => "Russian",
        _ => "Simplified Chinese",
    }
}

pub fn provider_display(code: &str) -> String {
    for (c, name) in PROVIDERS {
        if *c == code {
            return name.to_string();
        }
    }
    code.to_string()
}

pub fn config_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("SnapTranslate").join("config.ini")
}

impl Config {
    pub fn load() -> Config {
        let mut cfg = Config::default();
        let path = config_path();
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') || line.starts_with('[') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    let k = k.trim();
                    let v = v.trim();
                    match k {
                        "hotkey_mods" => {
                            if let Ok(n) = v.parse::<u32>() {
                                cfg.hotkey_mods = n & (MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN);
                                if cfg.hotkey_mods == 0 {
                                    cfg.hotkey_mods = HOTKEY_DEFAULT_MODS;
                                }
                            }
                        }
                        "hotkey_vk" => {
                            if let Ok(n) = v.parse::<u32>() {
                                if n > 0 && n <= 0xFF {
                                    cfg.hotkey_vk = n;
                                }
                            }
                        }
                        "provider" => {
                            if PROVIDERS.iter().any(|(c, _)| *c == v) {
                                cfg.provider = v.to_string();
                            }
                        }
                        "api_base" => {
                            if !v.is_empty() {
                                cfg.api_base = v.to_string();
                            }
                        }
                        "model" => {
                            if !v.is_empty() {
                                cfg.model = v.to_string();
                            }
                        }
                        "api_key" => cfg.api_key = v.to_string(),
                        "target_lang" => {
                            if TARGETS.iter().any(|(c, _)| *c == v) {
                                cfg.target_lang = v.to_string();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = config_path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("无法创建配置目录：{}", e))?;
        }
        let mut out = String::new();
        out.push_str("# 随手译 SnapTranslate 配置文件（UTF-8）\n");
        out.push_str(&format!("hotkey_mods={}\n", self.hotkey_mods));
        out.push_str(&format!("hotkey_vk={}\n", self.hotkey_vk));
        out.push_str(&format!("provider={}\n", self.provider));
        out.push_str(&format!("api_base={}\n", self.api_base.trim()));
        out.push_str(&format!("model={}\n", self.model.trim()));
        out.push_str(&format!("api_key={}\n", self.api_key.trim()));
        out.push_str(&format!("target_lang={}\n", self.target_lang));
        std::fs::write(&path, out).map_err(|e| format!("无法写入配置文件：{}", e))
    }
}
