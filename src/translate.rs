// Text cleanup + translation providers (MyMemory free API and OpenAI-compatible chat APIs).

use crate::config::{target_prompt_name, Config};
use crate::http;
use crate::json;

// ---------------------------------------------------------------------------
// Public entry points
// ---------------------------------------------------------------------------

pub fn translate(cfg: &Config, text: &str) -> Result<String, String> {
    let cleaned = clean_ocr_text(text);
    if cleaned.is_empty() {
        return Err("没有可翻译的文字".to_string());
    }
    if looks_like_target(&cleaned, &cfg.target_lang) {
        return Ok(cleaned);
    }
    let raw = match cfg.provider.as_str() {
        "openai" => translate_openai(cfg, &cleaned)?,
        _ => translate_mymemory(cfg, &cleaned)?,
    };
    let tidy = tidy_translation(&raw, &cfg.target_lang);
    if tidy.is_empty() {
        return Err("翻译服务返回了空结果".to_string());
    }
    Ok(tidy)
}

// ---------------------------------------------------------------------------
// OCR text cleanup
// ---------------------------------------------------------------------------

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2EBEF |
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xAC00..=0xD7AF | 0x1100..=0x11FF |
        0x3130..=0x318F)
}

fn is_cjk_punct(c: char) -> bool {
    matches!(c as u32,
        0x3000..=0x303F | 0xFF01..=0xFF0F | 0xFF1A..=0xFF20 | 0xFF3B..=0xFF40 |
        0xFF5B..=0xFF65 | 0x2018..=0x2027 | 0xFE30..=0xFE4F)
}

/// Remove OCR noise: trim every line, drop spaces that OCR inserts between CJK
/// characters / CJK punctuation, squeeze repeated spaces, collapse blank runs.
pub fn clean_ocr_text(text: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw_line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line = raw_line.trim();
        let chars: Vec<char> = line.chars().collect();
        let mut out = String::with_capacity(line.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == ' ' || c == '\t' || c == '\u{3000}' {
                // Find previous non-space and next non-space characters.
                let mut j = i;
                while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t' || chars[j] == '\u{3000}') {
                    j += 1;
                }
                let prev = out.chars().last();
                let next = chars.get(j).copied();
                let drop_space = match (prev, next) {
                    (Some(p), Some(n)) => {
                        (is_cjk(p) || is_cjk_punct(p)) && (is_cjk(n) || is_cjk_punct(n))
                            || (is_cjk_punct(p) && !n.is_ascii_alphanumeric())
                            || (is_cjk_punct(n) && !p.is_ascii_alphanumeric())
                    }
                    _ => true,
                };
                if !drop_space && !out.ends_with(' ') {
                    out.push(' ');
                }
                i = j;
            } else {
                out.push(c);
                i += 1;
            }
        }
        let trimmed = out.trim().to_string();
        if trimmed.is_empty() {
            // Drop leading blank lines and collapse consecutive blanks.
            if !lines.is_empty() && lines.last().map(|l| !l.is_empty()).unwrap_or(false) {
                lines.push(String::new());
            }
        } else {
            lines.push(trimmed);
        }
    }
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

/// Tidy a translation: clean spaces around CJK text, collapse blank lines, trim.
pub fn tidy_translation(text: &str, target: &str) -> String {
    let cjk_target = target.starts_with("zh") || target == "ja" || target == "ko";
    let mut lines: Vec<String> = Vec::new();
    for raw_line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line = raw_line.trim();
        if line.is_empty() {
            if !lines.is_empty() && !lines.last().unwrap().is_empty() {
                lines.push(String::new());
            }
            continue;
        }
        if !cjk_target {
            lines.push(line.to_string());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut out = String::with_capacity(line.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == ' ' {
                let mut j = i;
                while j < chars.len() && chars[j] == ' ' {
                    j += 1;
                }
                let prev = out.chars().last();
                let next = chars.get(j).copied();
                let drop_space = match (prev, next) {
                    (Some(p), Some(n)) => {
                        is_cjk(p) && (is_cjk(n) || is_cjk_punct(n))
                            || is_cjk_punct(p)
                            || (is_cjk(n) && is_cjk_punct(p))
                    }
                    _ => true,
                };
                if !drop_space && !out.ends_with(' ') {
                    out.push(' ');
                }
                i = j;
            } else {
                out.push(c);
                i += 1;
            }
        }
        lines.push(out.trim().to_string());
    }
    while lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.pop();
    }
    lines.join("\n")
}

/// Heuristic: if the text is already in the target language, skip the network call.
pub fn looks_like_target(text: &str, target: &str) -> bool {
    let mut letters = 0usize;
    let mut cjk = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    let mut cyrillic = 0usize;
    for c in text.chars() {
        if c.is_alphabetic() {
            letters += 1;
        }
        let u = c as u32;
        if (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u) {
            cjk += 1;
        } else if (0x3040..=0x30FF).contains(&u) {
            kana += 1;
        } else if (0xAC00..=0xD7AF).contains(&u) || (0x1100..=0x11FF).contains(&u) {
            hangul += 1;
        } else if c.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&u) {
            latin += 1;
        } else if (0x0400..=0x04FF).contains(&u) {
            cyrillic += 1;
        }
    }
    if letters == 0 {
        return true;
    }
    match target {
        "zh-Hans" | "zh-Hant" => {
            cjk * 100 >= letters * 55 && kana * 100 < letters * 20 && hangul * 100 < letters * 20
        }
        "ja" => kana * 100 >= letters * 8 || ((cjk + kana) * 100 >= letters * 70 && latin * 100 < letters * 15),
        "ko" => hangul * 100 >= letters * 55,
        "en" => latin * 100 >= letters * 92,
        "ru" => cyrillic * 100 >= letters * 55,
        "fr" | "de" | "es" => latin * 100 >= letters * 88,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// MyMemory (https://api.mymemory.translated.net) — free, no key required
// ---------------------------------------------------------------------------

fn mymemory_lang(code: &str) -> &'static str {
    match code {
        "zh-Hans" => "zh-CN",
        "zh-Hant" => "zh-TW",
        "en" => "en-GB",
        "ja" => "ja",
        "ko" => "ko",
        "fr" => "fr",
        "de" => "de",
        "es" => "es",
        "ru" => "ru",
        _ => "zh-CN",
    }
}

const MYMEMORY_MAX: usize = 450;

fn translate_mymemory(cfg: &Config, text: &str) -> Result<String, String> {
    let target = mymemory_lang(&cfg.target_lang);
    let chunks = split_chunks(text, MYMEMORY_MAX);
    let mut parts: Vec<String> = Vec::new();
    for chunk in chunks {
        let piece = mymemory_once(&chunk, target)?;
        parts.push(piece);
    }
    Ok(parts.join("\n"))
}

fn mymemory_once(text: &str, target: &str) -> Result<String, String> {
    let q = http::percent_encode(text);
    let pair = http::percent_encode(&format!("autodetect|{}", target));
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={}",
        q, pair
    );
    let mut last_err = String::new();
    for attempt in 0..2 {
        let resp = match http::request("GET", &url, &[("Accept", "application/json")], None, 15000) {
            Ok(r) => r,
            Err(e) => {
                last_err = e;
                if attempt == 0 {
                    continue;
                }
                break;
            }
        };
        if resp.status == 429 {
            return Err("MyMemory 免费翻译今日额度已用完，请明天再试，或在设置中改用 OpenAI 兼容接口".to_string());
        }
        if resp.status == 403 {
            return Err("MyMemory 免费翻译额度已用完，请在设置中改用 OpenAI 兼容接口，或明天再试".to_string());
        }
        if resp.status != 200 {
            last_err = format!("翻译服务返回错误（HTTP {}）", resp.status);
            if attempt == 0 {
                std::thread::sleep(std::time::Duration::from_millis(250));
                continue;
            }
            break;
        }
        let body = resp.text();
        let val = match json::parse(&body) {
            Ok(v) => v,
            Err(_) => {
                last_err = "翻译服务返回了无法解析的数据".to_string();
                if attempt == 0 {
                    continue;
                }
                break;
            }
        };
        let status = val
            .get("responseStatus")
            .and_then(|v| v.as_i64())
            .unwrap_or(200);
        let translated = val
            .get("responseData")
            .and_then(|d| d.get("translatedText"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if status == 200 {
            if translated.contains("MYMEMORY WARNING") {
                return Err("MyMemory 免费翻译今日额度已用完，请在设置中改用 OpenAI 兼容接口，或明天再试".to_string());
            }
            if translated.is_empty() {
                return Err("翻译服务返回了空结果".to_string());
            }
            return Ok(decode_html_entities(&translated));
        }
        let details = val
            .get("responseDetails")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let quota = matches!(val.get("quotaFinished"), Some(json::Value::Bool(true)));
        if status == 403 || quota {
            return Err("MyMemory 免费翻译今日额度已用完，请在设置中改用 OpenAI 兼容接口，或明天再试".to_string());
        }
        if !details.is_empty() {
            if details.to_ascii_lowercase().contains("query length limit") {
                last_err = "所选文字过多，超出了免费翻译接口的长度限制，请缩小选区后重试".to_string();
            } else {
                last_err = format!("翻译失败：{}", details);
            }
        } else {
            last_err = format!("翻译服务返回错误（{}）", status);
        }
        if attempt == 0 && status >= 500 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            continue;
        }
        break;
    }
    Err(last_err)
}

fn decode_html_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s.as_bytes()[i] == b'&' {
            let rest = &s[i..];
            if let Some(semi) = rest.find(';') {
                if semi <= 10 {
                    let ent = &rest[1..semi];
                    let rep: Option<String> = match ent {
                        "quot" | "#34" => Some("\"".to_string()),
                        "apos" | "#39" => Some("'".to_string()),
                        "amp" => Some("&".to_string()),
                        "lt" => Some("<".to_string()),
                        "gt" => Some(">".to_string()),
                        "nbsp" => Some(" ".to_string()),
                        _ => {
                            if let Some(hex) = ent.strip_prefix("#x").or_else(|| ent.strip_prefix("#X")) {
                                u32::from_str_radix(hex, 16)
                                    .ok()
                                    .and_then(char::from_u32)
                                    .map(|c| c.to_string())
                            } else if let Some(dec) = ent.strip_prefix('#') {
                                dec.parse::<u32>().ok().and_then(char::from_u32).map(|c| c.to_string())
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(r) = rep {
                        out.push_str(&r);
                        i += semi + 1;
                        continue;
                    }
                }
            }
            out.push('&');
            i += 1;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// Split text into chunks of at most `max` chars, preferring paragraph, line,
/// sentence separators, then hard-splitting long runs by character count.
fn split_chunks(text: &str, max: usize) -> Vec<String> {
    if text.chars().count() <= max {
        return vec![text.to_string()];
    }
    let mut units: Vec<String> = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            continue;
        }
        if para.chars().count() <= max {
            units.push(para.to_string());
            continue;
        }
        // Split long line on sentence boundaries (keep the delimiter with the sentence).
        let mut cur = String::new();
        let mut cur_len = 0usize;
        for ch in para.chars() {
            cur.push(ch);
            cur_len += 1;
            let is_bound = matches!(
                ch,
                '.' | '!' | '?' | ';' | '。' | '！' | '？' | '；' | '，' | '、' | ',' | '：' | ':'
            );
            if is_bound && cur_len >= 40 {
                units.push(cur.trim().to_string());
                cur.clear();
                cur_len = 0;
            }
        }
        if !cur.trim().is_empty() {
            units.push(cur.trim().to_string());
        }
    }
    // Hard-split any unit still longer than max.
    let mut pieces: Vec<String> = Vec::new();
    for u in units {
        if u.chars().count() <= max {
            pieces.push(u);
        } else {
            let mut cur = String::new();
            let mut cnt = 0usize;
            for ch in u.chars() {
                cur.push(ch);
                cnt += 1;
                if cnt >= max {
                    pieces.push(std::mem::take(&mut cur));
                    cnt = 0;
                }
            }
            if !cur.is_empty() {
                pieces.push(cur);
            }
        }
    }
    // Greedily merge pieces into chunks <= max.
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_len = 0usize;
    for p in pieces {
        let plen = p.chars().count();
        if cur_len + 1 + plen > max && !cur.is_empty() {
            chunks.push(std::mem::take(&mut cur));
            cur_len = 0;
        }
        if !cur.is_empty() {
            cur.push('\n');
            cur_len += 1;
        }
        cur.push_str(&p);
        cur_len += plen;
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    if chunks.is_empty() {
        chunks.push(text.to_string());
    }
    chunks
}

// ---------------------------------------------------------------------------
// OpenAI-compatible chat completions (DeepSeek, OpenAI, Moonshot, Ollama, ...)
// ---------------------------------------------------------------------------

pub fn openai_endpoint(base: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("请先在设置中填写 API 地址（API Base）".to_string());
    }
    let u = http::parse_url(base)?;
    if base.ends_with("/chat/completions") {
        return Ok(base.to_string());
    }
    let path = u.path.trim_end_matches('/');
    if path.is_empty() || path == "/" {
        Ok(format!("{}/v1/chat/completions", base))
    } else {
        Ok(format!("{}/chat/completions", base))
    }
}

fn translate_openai(cfg: &Config, text: &str) -> Result<String, String> {
    let api_key = cfg.api_key.trim();
    if api_key.is_empty() {
        return Err("尚未配置 API Key，请在设置中填写 API Key 后再试".to_string());
    }
    let endpoint = openai_endpoint(&cfg.api_base)?;
    let model = {
        let m = cfg.model.trim();
        if m.is_empty() {
            "deepseek-chat"
        } else {
            m
        }
    };
    let target_name = target_prompt_name(&cfg.target_lang);
    let system = format!(
        "You are a professional translation engine. Translate the user's text into {}. Preserve the original formatting and line breaks. Output only the translation with no explanations, notes or quotation marks. If the text is already in {}, return it unchanged.",
        target_name, target_name
    );
    let body = format!(
        "{{\"model\":\"{}\",\"messages\":[{{\"role\":\"system\",\"content\":\"{}\"}},{{\"role\":\"user\",\"content\":\"{}\"}}],\"temperature\":0.2,\"stream\":false}}",
        json::escape(model),
        json::escape(&system),
        json::escape(text)
    );
    let auth = format!("Bearer {}", api_key);
    let resp = http::request(
        "POST",
        &endpoint,
        &[
            ("Content-Type", "application/json"),
            ("Authorization", &auth),
            ("Accept", "application/json"),
        ],
        Some(body.as_bytes()),
        45000,
    )?;
    let text_body = resp.text();
    if resp.status != 200 {
        let mut msg = String::new();
        if let Ok(v) = json::parse(&text_body) {
            if let Some(m) = v.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()) {
                msg = m.to_string();
            } else if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
                msg = m.to_string();
            }
        }
        let friendly = match resp.status {
            401 => "API Key 无效或已过期，请检查设置中的 API Key".to_string(),
            402 => "API 账户余额不足，请充值后再试".to_string(),
            404 => format!("接口地址不存在（HTTP 404），请检查 API Base 是否填写正确：{}", endpoint),
            429 => "请求过于频繁或额度已用完（HTTP 429），请稍后重试".to_string(),
            500..=599 => "翻译服务暂时不可用，请稍后重试".to_string(),
            s => format!("翻译接口返回错误（HTTP {}）", s),
        };
        return Err(if msg.is_empty() {
            friendly
        } else {
            format!("{}（{}）", friendly, clip_msg(&msg))
        });
    }
    let val = json::parse(&text_body).map_err(|_| "翻译接口返回了无法解析的数据".to_string())?;
    if let Some(err) = val.get("error") {
        if let Some(m) = err.get("message").and_then(|m| m.as_str()) {
            return Err(format!("翻译接口返回错误：{}", clip_msg(m)));
        }
    }
    let content = val
        .get("choices")
        .and_then(|c| c.index(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .ok_or_else(|| "翻译接口返回的数据格式异常".to_string())?;
    let cleaned = strip_quotes(content.trim());
    if cleaned.is_empty() {
        return Err("翻译接口返回了空结果".to_string());
    }
    Ok(cleaned)
}

fn strip_quotes(s: &str) -> String {
    let mut cur = s.trim();
    loop {
        let chars: Vec<char> = cur.chars().collect();
        if chars.len() >= 2 {
            let first = chars[0];
            let last = chars[chars.len() - 1];
            let paired = (first == '"' && last == '"')
                || (first == '\'' && last == '\'')
                || (first == '“' && last == '”')
                || (first == '「' && last == '」')
                || (first == '『' && last == '』');
            if paired {
                cur = &cur[first.len_utf8()..cur.len() - last.len_utf8()];
                cur = cur.trim();
                continue;
            }
        }
        break;
    }
    cur.to_string()
}

fn clip_msg(s: &str) -> String {
    let one_line: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    let t = one_line.trim();
    if t.chars().count() > 160 {
        let cut: String = t.chars().take(160).collect();
        format!("{}…", cut)
    } else {
        t.to_string()
    }
}

// ---------------------------------------------------------------------------
// Tests / self-check helpers
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_cjk_spaces() {
        assert_eq!(clean_ocr_text("你 好 ， 世 界\n\n  Hello  world  \n"), "你好，世界\n\nHello world");
    }

    #[test]
    fn chunks_respect_limit() {
        let long: String = "This is a sentence. ".repeat(80);
        let chunks = split_chunks(&long, 450);
        assert!(chunks.len() > 1);
        for c in &chunks {
            assert!(c.chars().count() <= 450, "chunk too long: {}", c.chars().count());
        }
    }

    #[test]
    fn endpoint_forms() {
        assert_eq!(openai_endpoint("https://api.deepseek.com").unwrap(), "https://api.deepseek.com/v1/chat/completions");
        assert_eq!(openai_endpoint("https://api.openai.com/v1/").unwrap(), "https://api.openai.com/v1/chat/completions");
        assert_eq!(openai_endpoint("http://127.0.0.1:8080/v1/chat/completions").unwrap(), "http://127.0.0.1:8080/v1/chat/completions");
    }
}
