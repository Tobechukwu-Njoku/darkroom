//! Only the socket peer can establish trust. Never infer it from a forwarded address.
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    net::IpAddr,
    sync::{Mutex, Once},
    time::{Duration, Instant},
};

use axum::http::HeaderMap;
use ipnet::IpNet;

use crate::jsenv::{Env, js_trim};

const DEFAULT_NETWORKS: &str =
    "127.0.0.0/8,::1/128,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,fc00::/7";

#[derive(Clone)]
pub(crate) struct Proxies {
    networks: Vec<IpNet>,
    hops: usize,
}

impl Proxies {
    pub(crate) fn from_env(env: &Env) -> Self {
        let hops = env
            .get("TRUST_PROXY_HOPS", "1")
            .parse::<i32>()
            .unwrap_or_else(|_| {
                tracing::warn!("invalid TRUST_PROXY_HOPS, using 1");
                1
            })
            .clamp(1, 32);
        let raw = js_trim(env.raw("TRUSTED_PROXIES").unwrap_or(DEFAULT_NETWORKS));
        let networks = if raw.is_empty() {
            Vec::new()
        } else {
            raw.split(',')
                .map(|cidr| js_trim(cidr).parse())
                .collect::<Result<_, _>>()
                .unwrap_or_else(|_| {
                    tracing::warn!("invalid TRUSTED_PROXIES, ignoring forwarded addresses");
                    Vec::new()
                })
        };
        Self {
            networks,
            hops: usize::try_from(hops).expect("clamped"),
        }
    }

    pub(super) fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        static UNTRUSTED: Once = Once::new();
        static INVALID_CHAIN: Once = Once::new();
        let peer = peer.to_canonical();
        if !self.networks.iter().any(|net| net.contains(&peer)) {
            UNTRUSTED.call_once(|| tracing::warn!("untrusted proxy peer, using socket address"));
            return peer;
        }
        let mut real = headers.get_all("x-real-ip").iter();
        if let (Some(value), None) = (real.next(), real.next())
            && let Some(ip) = value.to_str().ok().and_then(parse_ip)
        {
            return ip;
        }
        // Reverse both the fields and the entries. Never discard an empty slot or
        // malformed suffix and accidentally advance into an untrusted prefix.
        let chain = headers.get_all("x-forwarded-for");
        let mut ips = chain
            .iter()
            .rev()
            .flat_map(|value| value.as_bytes().rsplit(|&b| b == b','))
            .map(|value| std::str::from_utf8(value).ok().and_then(parse_ip));
        if (0..self.hops).all(|_| ips.next().flatten().is_some())
            && let Some(Some(ip)) = ips.next()
        {
            return ip;
        }
        INVALID_CHAIN
            .call_once(|| tracing::warn!("short or invalid proxy chain, using socket address"));
        peer
    }
}

fn parse_ip(value: &str) -> Option<IpAddr> {
    Some(
        value
            .trim_matches([' ', '\t'])
            .parse::<IpAddr>()
            .ok()?
            .to_canonical(),
    )
}

const WINDOW: Duration = Duration::from_mins(15);
const LIMIT: usize = 5;
const MAX_CLIENTS: usize = 4096;

#[derive(Default)]
pub(super) struct Limiter(Mutex<Buckets>);

impl Limiter {
    pub(super) fn allows(&self, ip: IpAddr) -> bool {
        let mut buckets = self.0.lock().expect("limiter lock");
        buckets.record(ip, Instant::now())
    }
}

#[derive(Default)]
struct Buckets {
    hits: HashMap<IpAddr, VecDeque<Instant>>,
    latest: BTreeSet<(Instant, IpAddr)>,
}

impl Buckets {
    fn record(&mut self, ip: IpAddr, now: Instant) -> bool {
        while let Some(&(last, client)) = self.latest.first()
            && now.duration_since(last) >= WINDOW
        {
            self.latest.pop_first();
            self.hits.remove(&client);
        }
        // Fail closed at capacity. Churning new addresses must not evict a live limit.
        if self.hits.len() >= MAX_CLIENTS && !self.hits.contains_key(&ip) {
            return false;
        }
        let hits = self
            .hits
            .entry(ip)
            .or_insert_with(|| VecDeque::with_capacity(LIMIT));
        if let Some(&last) = hits.back() {
            self.latest.remove(&(last, ip));
        }
        hits.retain(|&hit| now.duration_since(hit) < WINDOW);
        let allowed = hits.len() < LIMIT;
        // Node counts refused attempts too. Only the five latest can affect the next decision.
        if !allowed {
            hits.pop_front();
        }
        hits.push_back(now);
        self.latest.insert((now, ip));
        allowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(s: &str) -> IpAddr {
        s.parse().expect("address")
    }

    #[test]
    fn sliding_window_counts_denials_and_releases_each_expired_hit() {
        let mut buckets = Buckets::default();
        let start = Instant::now();
        let client = ip("::1");
        for second in 0..6 {
            assert_eq!(
                buckets.record(client, start + Duration::from_secs(second)),
                second < LIMIT as u64
            );
        }
        // At t=900, five hits (including the rejection) are still live.
        assert!(!buckets.record(client, start + WINDOW));
        assert!(buckets.record(client, start + WINDOW + Duration::from_secs(2)));
        assert!(buckets.record(client, start + 2 * WINDOW));
    }

    #[test]
    fn bounded_even_under_churn_and_repeated_rejections() {
        let mut buckets = Buckets::default();
        let now = Instant::now();
        let first = ip("0.0.0.0");
        for i in 0..MAX_CLIENTS * 2 {
            let client = Ipv4Addr::from(u32::try_from(i).expect("small index")).into();
            assert_eq!(buckets.record(client, now), i < MAX_CLIENTS);
            buckets.record(first, now);
        }
        assert_eq!(buckets.hits.len(), MAX_CLIENTS);
        assert_eq!(buckets.latest.len(), MAX_CLIENTS);
        assert_eq!(buckets.hits[&first].len(), LIMIT);
        assert!(!buckets.record(first, now));
        assert!(buckets.record(ip("::1"), now + WINDOW));
        assert_eq!(buckets.hits.len(), 1);
        assert_eq!(buckets.latest.len(), 1);
    }

    #[test]
    fn two_hops_repeated_fields_and_exact_length_fallback() {
        let mut env = Env::empty();
        env.set("TRUST_PROXY_HOPS", "2");
        let proxies = Proxies::from_env(&env);
        let peer = ip("10.1.2.3");
        let mut h = HeaderMap::new();
        let xff = "x-forwarded-for";
        h.append(xff, "198.51.100.5, 2001:db8::42".parse().expect("chain"));
        assert_eq!(proxies.client(peer, &h), peer);
        h.append(xff, "10.1.2.1, 10.1.2.2".parse().expect("chain"));
        for value in ["[::1]", "for=::1", "192.0.2.1,192.0.2.2", "bogus"] {
            h.insert("x-real-ip", value.parse().expect("header"));
            assert_eq!(proxies.client(peer, &h), ip("2001:db8::42"));
        }
        h.insert("x-real-ip", "::ffff:192.0.2.4".parse().expect("header"));
        assert_eq!(proxies.client(peer, &h), ip("192.0.2.4"));
        h.append("x-real-ip", "::1".parse().expect("header"));
        assert_eq!(proxies.client(peer, &h), ip("2001:db8::42"));
        h.insert(
            xff,
            axum::http::HeaderValue::from_bytes(b"\xff, 192.0.2.1, 10.1.2.1, 10.1.2.2")
                .expect("opaque prefix"),
        );
        assert_eq!(proxies.client(peer, &h), ip("192.0.2.1"));
        h.insert(xff, "192.0.2.1, , 10.1.2.2".parse().expect("chain"));
        assert_eq!(proxies.client(peer, &h), peer);
    }

    #[test]
    fn cidr_list_defaults_explicit_none_and_invalid_configuration() {
        let mut env = Env::empty();
        let mut h = HeaderMap::new();
        h.insert("x-real-ip", "192.0.2.1".parse().expect("visitor"));
        let client = |env: &Env, peer: &str| Proxies::from_env(env).client(ip(peer), &h);
        for peer in [
            "127.0.0.1",
            "::1",
            "::ffff:10.2.3.4",
            "172.31.1.1",
            "192.168.1.1",
            "fd00::1",
        ] {
            assert_eq!(client(&env, peer), ip("192.0.2.1"));
        }
        for list in ["", " ", "127.0.0.0/8,invalid", "203.0.113.0/24"] {
            env.set("TRUSTED_PROXIES", list);
            assert_eq!(client(&env, "127.0.0.1"), ip("127.0.0.1"));
        }
        assert_eq!(client(&env, "203.0.113.4"), ip("192.0.2.1"));
        for (value, expected) in [("0", 1), ("99", 32), ("1x", 1)] {
            env.set("TRUST_PROXY_HOPS", value);
            assert_eq!(Proxies::from_env(&env).hops, expected);
        }
    }
}
