//! The only part of STUN (RFC 5389) that we need: "which address do I have on the internet?"
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const COOKIE: [u8; 4] = [0x21, 0x12, 0xA4, 0x42];

pub fn request(id: &[u8; 12]) -> [u8; 20] {
    let mut p = [0u8; 20];
    p[1] = 1; // Binding Request
    p[4..8].copy_from_slice(&COOKIE);
    p[8..].copy_from_slice(id);
    p
}

pub fn is_stun(p: &[u8]) -> bool {
    p.len() >= 20 && p[0] & 0xC0 == 0 && p[4..8] == COOKIE
}

/// The publisher's server answers a request with this.
pub fn answer(p: &[u8], from: SocketAddr) -> Option<Vec<u8>> {
    if !is_stun(p) || p[..2] != [0, 1] { return None }
    let from = SocketAddr::new(from.ip().to_canonical(), from.port());
    let ip = match from.ip() { IpAddr::V4(v) => v.octets().to_vec(), IpAddr::V6(v) => v.octets().to_vec() };
    let mut out = vec![1, 1, 0, 8 + ip.len() as u8];
    out.extend_from_slice(&p[4..20]);
    out.extend([0, 0x20, 0, 4 + ip.len() as u8, 0, if ip.len() == 4 { 1 } else { 2 }]);
    out.extend((from.port() ^ 0x2112).to_be_bytes());
    out.extend(ip.iter().zip(&p[4..20]).map(|(a, b)| a ^ b));
    Some(out)
}

pub fn parse(p: &[u8], id: &[u8; 12]) -> Option<SocketAddr> {
    if !is_stun(p) || p[..2] != [1, 1] || p[8..20] != id[..] { return None }
    let mut at = 20;
    while let Some(h) = p.get(at..at + 4) {
        let (kind, len) = (u16::from_be_bytes([h[0], h[1]]), u16::from_be_bytes([h[2], h[3]]) as usize);
        let v = p.get(at + 4..at + 4 + len)?;
        // Old servers send the address without XOR (1).
        if (kind == 0x20 || kind == 1) && len >= 8 {
            let mask: &[u8] = if kind == 0x20 { &p[4..20] } else { &[0; 16] };
            let port = u16::from_be_bytes([v[2] ^ mask[0], v[3] ^ mask[1]]);
            let ip: Vec<u8> = v[4..].iter().zip(mask).map(|(a, b)| a ^ b).collect();
            return match v[1] {
                1 => Some((Ipv4Addr::from(<[u8; 4]>::try_from(&ip[..4]).ok()?), port).into()),
                2 => Some((Ipv6Addr::from(<[u8; 16]>::try_from(ip.get(..16)?).ok()?), port).into()),
                _ => None,
            };
        }
        at += 4 + len.div_ceil(4) * 4;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let id = [9; 12];
        for a in ["203.0.113.7:51234", "[2001:db8::5]:443"] {
            let a: SocketAddr = a.parse().unwrap();
            assert_eq!(parse(&answer(&request(&id), a).unwrap(), &id), Some(a));
        }
        assert_eq!(parse(&answer(&request(&id), "1.2.3.4:5".parse().unwrap()).unwrap(), &[8; 12]), None);
    }

    /// The sample response in RFC 5769, section 2.2.
    #[test]
    fn standard_example() {
        let p = hex::decode("0101003c2112a442b7e7a701bc34d686fa87dfae8022000b7465737420766563746f7220002000080001a147e112a643\
000800142b91f599fd9e90c38c7489f92af9ba53f06be7d780280004c07d4c96").unwrap();
        let id: [u8; 12] = p[8..20].try_into().unwrap();
        assert_eq!(parse(&p, &id), Some("192.0.2.1:32853".parse().unwrap()));
        for n in 0..p.len() { parse(&p[..n], &id); } // a truncated packet must not crash it
    }
}
