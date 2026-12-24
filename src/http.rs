// Minimal HTTPS/HTTP client built on WinHTTP (no TLS crates needed).

use std::ffi::c_void;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

use crate::util::wide;

pub struct Url {
    pub secure: bool,
    pub host: String,
    pub port: u16,
    pub path: String,
}

pub fn parse_url(url: &str) -> Result<Url, String> {
    let url = url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| "无效的 URL（需以 http:// 或 https:// 开头）".to_string())?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        other => return Err(format!("不支持的协议：{}", other)),
    };
    let idx = rest.find(|c| c == '/' || c == '?').unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(idx);
    // Strip optional userinfo
    let authority = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    let (host, port_str) = if authority.starts_with('[') {
        // IPv6 literal [::1]:8080
        let end = authority
            .find(']')
            .ok_or_else(|| "无效的 URL（IPv6 地址缺少 ]）".to_string())?;
        let host = &authority[..=end];
        let rest = &authority[end + 1..];
        let port = rest.strip_prefix(':').unwrap_or("");
        (host.to_string(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        (h.to_string(), p)
    } else {
        (authority.to_string(), "")
    };
    if host.is_empty() {
        return Err("无效的 URL（缺少主机名）".to_string());
    }
    let port: u16 = if port_str.is_empty() {
        if secure { 443 } else { 80 }
    } else {
        port_str
            .parse::<u16>()
            .map_err(|_| format!("无效的 URL 端口：{}", port_str))?
    };
    let path = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{}", tail)
    } else {
        tail.to_string()
    };
    Ok(Url {
        secure,
        host: host.trim_matches(['[', ']']).to_string(),
        port,
        path,
    })
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for &b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{:02X}", b));
            }
        }
    }
    out
}

pub struct HttpResponse {
    pub status: u32,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

struct Handle(*mut c_void);

impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
}

const WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS: u32 = 2;

pub fn request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout_ms: u32,
) -> Result<HttpResponse, String> {
    let u = parse_url(url)?;
    unsafe {
        let agent = wide("SnapTranslate/1.0");
        let mut session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        );
        if session.is_null() {
            session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                std::ptr::null(),
                std::ptr::null(),
                0,
            );
        }
        if session.is_null() {
            return Err(format!("初始化网络组件失败（错误码 {}）", GetLastError()));
        }
        let session = Handle(session);
        WinHttpSetTimeouts(session.0, 5000, 5000, 10000, timeout_ms as i32);

        let host_w = wide(&u.host);
        let connect = WinHttpConnect(session.0, host_w.as_ptr(), u.port, 0);
        if connect.is_null() {
            return Err(format!("连接服务器失败（错误码 {}）", GetLastError()));
        }
        let connect = Handle(connect);

        let method_w = wide(method);
        let path_w = wide(&u.path);
        let mut flags: u32 = 0;
        if u.secure {
            flags |= WINHTTP_FLAG_SECURE;
        }
        let req = WinHttpOpenRequest(
            connect.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        );
        if req.is_null() {
            return Err(format!("创建请求失败（错误码 {}）", GetLastError()));
        }
        let req = Handle(req);

        let policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            &policy as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let mut hs = String::new();
        for (k, v) in headers {
            hs.push_str(k);
            hs.push_str(": ");
            hs.push_str(v);
            hs.push_str("\r\n");
        }
        let hs_w = wide(&hs);
        let (body_ptr, body_len) = match body {
            Some(b) => (b.as_ptr() as *const c_void, b.len() as u32),
            None => (std::ptr::null(), 0),
        };
        let ok = WinHttpSendRequest(
            req.0,
            if hs.is_empty() {
                std::ptr::null()
            } else {
                hs_w.as_ptr()
            },
            if hs.is_empty() {
                0
            } else {
                (hs_w.len() - 1) as u32
            },
            body_ptr,
            body_len,
            body_len,
            0,
        );
        if ok == 0 {
            return Err(format!(
                "发送请求失败：{}（错误码 {}）",
                if u.secure { "无法连接服务器或 TLS 握手失败" } else { "无法连接服务器" },
                GetLastError()
            ));
        }
        if WinHttpReceiveResponse(req.0, std::ptr::null_mut()) == 0 {
            return Err(format!("等待服务器响应失败（错误码 {}）", GetLastError()));
        }

        let mut status: u32 = 0;
        let mut len: u32 = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            &mut status as *mut u32 as *mut c_void,
            &mut len,
            std::ptr::null_mut(),
        );

        let mut out: Vec<u8> = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 {
                return Err(format!("读取响应失败（错误码 {}）", GetLastError()));
            }
            if avail == 0 {
                break;
            }
            let want = avail.min(65536) as usize;
            let mut buf = vec![0u8; want];
            let mut read: u32 = 0;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, want as u32, &mut read) == 0 {
                return Err(format!("读取响应数据失败（错误码 {}）", GetLastError()));
            }
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
            if out.len() > 8 * 1024 * 1024 {
                return Err("服务器响应过大".to_string());
            }
        }
        Ok(HttpResponse { status, body: out })
    }
}
