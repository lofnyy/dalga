//! A small HTTP client. On Windows it uses the system's own WinHTTP: HTTPS, certificates and proxy
//! settings come from there, and the library doesn't grow.
use anyhow::{ensure, Context, Result};
use std::time::Duration;

pub struct Reply {
    pub code: u16,
    pub body: Vec<u8>,
}

pub type Headers<'a> = &'a [(&'a str, &'a str)];

#[cfg(windows)]
mod os {
    use super::*;
    use std::{ffi::c_void, net::IpAddr, ptr::{null, null_mut}};
    use windows_sys::Win32::Networking::WinHttp::*;

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) { unsafe { WinHttpCloseHandle(self.0); } }
    }
    // WinHTTP handles can be shared between threads.
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Handle {
        fn new(p: *mut c_void) -> Result<Self> {
            if p.is_null() { Err(last()) } else { Ok(Self(p)) }
        }
    }

    fn last() -> anyhow::Error {
        let e = std::io::Error::last_os_error();
        // The system's message table doesn't contain the text of WinHTTP errors.
        match e.raw_os_error().unwrap_or(0) as u32 {
            ERROR_WINHTTP_NAME_NOT_RESOLVED => anyhow::anyhow!("couldn't find the server's address"),
            ERROR_WINHTTP_CANNOT_CONNECT => anyhow::anyhow!("couldn't connect to the server"),
            ERROR_WINHTTP_TIMEOUT => anyhow::anyhow!("the server didn't answer in time"),
            ERROR_WINHTTP_SECURE_FAILURE => anyhow::anyhow!("the server's certificate is invalid"),
            c @ 12000..12200 => anyhow::anyhow!("network error ({c})"),
            _ => e.into(),
        }
    }

    fn ok(r: i32) -> Result<()> {
        if r == 0 { Err(last()) } else { Ok(()) }
    }

    pub struct Http { conn: Handle, _session: Handle, secure: bool, prefix: String }

    impl Http {
        pub fn new(base: &str) -> Result<Self> {
            let (scheme, rest) = base.split_once("://").context("the server address must start with http:// or https://")?;
            let secure = match scheme { "https" => true, "http" => false, _ => anyhow::bail!("the server address must start with http:// or https://") };
            let (host, prefix) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let (name, port) = match host.rsplit_once(':') {
                Some((n, p)) if !p.contains(']') => (n, p.parse().context("the port number in the server address is invalid")?),
                _ => (host, if secure { 443 } else { 80 }),
            };
            ensure!(!name.is_empty(), "the server address is empty");
            // A server on this computer or on the local network isn't reached through a proxy.
            let near = name == "localhost" || name.trim_matches(['[', ']']).parse::<IpAddr>().is_ok_and(|i| !swarmpatch_core::api::is_public(i));
            let proxy = if near { WINHTTP_ACCESS_TYPE_NO_PROXY } else { WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY };
            unsafe {
                let agent = crate::host::wide(concat!("swarmpatch/", env!("CARGO_PKG_VERSION")));
                let session = Handle::new(WinHttpOpen(agent.as_ptr(), proxy, null(), null(), 0))?;
                let conn = Handle::new(WinHttpConnect(session.0, crate::host::wide(name).as_ptr(), port, 0))?;
                Ok(Self { conn, _session: session, secure, prefix: prefix.trim_end_matches('/').into() })
            }
        }

        pub fn send(&self, method: &str, path: &str, headers: Headers, body: &[u8], limit: usize, idle: Duration) -> Result<Reply> {
            let (verb, path) = (crate::host::wide(method), crate::host::wide(format!("{}{path}", self.prefix)));
            let flags = if self.secure { WINHTTP_FLAG_SECURE } else { 0 };
            unsafe {
                let r = Handle::new(WinHttpOpenRequest(self.conn.0, verb.as_ptr(), path.as_ptr(), null(), null(), null(), flags))?;
                ok(WinHttpSetTimeouts(r.0, 10_000, 10_000, 30_000, idle.as_millis() as i32))?;
                for (k, v) in headers {
                    let h = crate::host::wide(format!("{k}: {v}"));
                    ok(WinHttpAddRequestHeaders(r.0, h.as_ptr(), u32::MAX, WINHTTP_ADDREQ_FLAG_ADD))?;
                }
                let len = body.len() as u32;
                ok(WinHttpSendRequest(r.0, null(), 0, body.as_ptr().cast(), len, len, 0))?;
                ok(WinHttpReceiveResponse(r.0, null_mut()))?;
                let (mut code, mut size) = (0u32, 4u32);
                ok(WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, null(),
                    (&raw mut code).cast(), &mut size, null_mut()))?;
                let (mut out, mut buf) = (Vec::new(), vec![0u8; 64 * 1024]);
                loop {
                    let mut n = 0;
                    ok(WinHttpReadData(r.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n))?;
                    if n == 0 { break }
                    out.extend_from_slice(&buf[..n as usize]);
                    ensure!(out.len() <= limit, "the server's reply is too large");
                }
                Ok(Reply { code: code as u16, body: out })
            }
        }
    }
}

#[cfg(unix)]
mod os {
    use super::*;
    use std::io::Read;

    pub struct Http { agent: ureq::Agent, base: String }

    impl Http {
        pub fn new(base: &str) -> Result<Self> {
            ensure!(base.starts_with("http://") || base.starts_with("https://"), "the server address must start with http:// or https://");
            #[allow(unused_mut)]
            let mut c = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(10)));
            #[cfg(target_vendor = "apple")]
            { c = c.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build()); }
            Ok(Self { agent: c.build().into(), base: base.trim_end_matches('/').into() })
        }

        fn run<B: ureq::AsSendBody>(&self, r: ureq::http::Request<B>, idle: Duration) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
            self.agent.run(self.agent.configure_request(r).timeout_recv_response(Some(idle)).timeout_recv_body(Some(idle * 10)).build())
        }

        pub fn send(&self, method: &str, path: &str, headers: Headers, body: &[u8], limit: usize, idle: Duration) -> Result<Reply> {
            let mut r = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.base));
            for (k, v) in headers { r = r.header(*k, *v) }
            let res = if method == "GET" { self.run(r.body(())?, idle) } else { self.run(r.body(body)?, idle) };
            let mut res = res.context("couldn't reach the server")?;
            let mut out = Vec::new();
            res.body_mut().as_reader().take(limit as u64 + 1).read_to_end(&mut out)?;
            ensure!(out.len() <= limit, "the server's reply is too large");
            Ok(Reply { code: res.status().as_u16(), body: out })
        }
    }
}

pub use os::Http;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_addresses() {
        for a in ["example.com", "ftp://x", "http://"] { assert!(Http::new(a).is_err() || cfg!(unix), "{a}") }
        assert!(Http::new("http://127.0.0.1:1/path/").is_ok() && Http::new("https://example.com").is_ok() && Http::new("http://[::1]:80").is_ok());
        // A closed port must return a clear error, not crash.
        assert!(Http::new("http://127.0.0.1:9").unwrap().send("GET", "/", &[], b"", 10, Duration::from_secs(2)).is_err());
    }
}
