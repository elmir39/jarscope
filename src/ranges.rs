use std::cmp::Ordering;
use std::fmt;

// Product of `Range::all` is capped so hostile metadata can't blow up memory.
const MAX_ALTERNATIVES: usize = 256;

#[derive(Debug, Clone)]
pub struct Version(Vec<u32>);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        // Fabric writes `1.21-` to mean "including pre-releases"; we compare release numbers only.
        let core = s.find(['-', '+']).map_or(s, |i| &s[..i]);
        let mut parts = Vec::new();
        for part in core.split('.') {
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            parts.push(part.parse::<u32>().ok()?);
        }
        Some(Version(parts))
    }

    fn part(&self, i: usize) -> u32 {
        self.0.get(i).copied().unwrap_or(0)
    }

    fn with_part_bumped(&self, i: usize) -> Option<Version> {
        let mut parts: Vec<u32> = (0..=i).map(|j| self.part(j)).collect();
        parts[i] = parts[i].checked_add(1)?;
        Some(Version(parts))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let len = self.0.len().max(other.0.len());
        (0..len)
            .map(|i| self.part(i).cmp(&other.part(i)))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Version {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Version {}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, p) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str(".")?;
            }
            write!(f, "{p}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Ge,
    Gt,
    Le,
    Lt,
    Eq,
}

#[derive(Debug, Clone)]
struct Bound {
    op: Op,
    version: Version,
}

impl Bound {
    fn new(op: Op, version: Version) -> Bound {
        Bound { op, version }
    }

    fn matches(&self, v: &Version) -> bool {
        let ord = v.cmp(&self.version);
        match self.op {
            Op::Ge => ord.is_ge(),
            Op::Gt => ord.is_gt(),
            Op::Le => ord.is_le(),
            Op::Lt => ord.is_lt(),
            Op::Eq => ord.is_eq(),
        }
    }
}

// An empty AND matches everything.
#[derive(Debug, Clone)]
pub struct Range(Vec<Vec<Bound>>);

impl Range {
    pub fn exact(v: Version) -> Range {
        Range(vec![vec![Bound::new(Op::Eq, v)]])
    }

    pub fn contains(&self, v: &Version) -> bool {
        self.0.iter().any(|all| all.iter().all(|b| b.matches(v)))
    }

    pub fn bounds(&self) -> impl Iterator<Item = &Version> {
        self.0.iter().flatten().map(|b| &b.version)
    }

    pub fn any(ranges: Vec<Range>) -> Range {
        Range(ranges.into_iter().flat_map(|r| r.0).collect())
    }

    // None past MAX_ALTERNATIVES.
    pub fn all(ranges: Vec<Range>) -> Option<Range> {
        let mut acc = vec![Vec::new()];
        for r in ranges {
            if acc.len().saturating_mul(r.0.len()) > MAX_ALTERNATIVES {
                return None;
            }
            let mut next = Vec::with_capacity(acc.len() * r.0.len());
            for a in &acc {
                for b in &r.0 {
                    let mut both = a.clone();
                    both.extend(b.iter().cloned());
                    next.push(both);
                }
            }
            acc = next;
        }
        Some(Range(acc))
    }

    pub fn fabric(s: &str) -> Option<Range> {
        let mut bounds = Vec::new();
        let mut terms = 0;
        for term in s.split_ascii_whitespace() {
            terms += 1;
            bounds.extend(fabric_term(term)?);
        }
        (terms > 0).then(|| Range(vec![bounds]))
    }

    // A bare version is exactly that version. Forge's own parser treats it as a soft
    // "recommended" version matching anything, but in a mods.toml the author means that
    // version, and the mismatch warning should fire for a 1.20.1 mod in a 1.21.1 folder.
    pub fn maven(s: &str) -> Option<Range> {
        let s = s.trim();
        if !s.starts_with(['[', '(']) {
            return Version::parse(s).map(Range::exact);
        }
        let mut alts = Vec::new();
        let mut rest = s;
        loop {
            let open = rest.chars().next()?;
            let close = rest.find([']', ')'])?;
            let inner = &rest[1..close];
            let closed_incl = rest[close..].starts_with(']');
            alts.push(maven_interval(open == '[', inner, closed_incl)?);
            rest = rest[close + 1..].trim_start();
            if rest.is_empty() {
                return Some(Range(alts));
            }
            rest = rest.strip_prefix(',')?.trim_start();
            if !rest.starts_with(['[', '(']) {
                return None;
            }
        }
    }
}

fn maven_interval(lo_incl: bool, inner: &str, hi_incl: bool) -> Option<Vec<Bound>> {
    let mut bounds = Vec::new();
    match inner.split_once(',') {
        None => {
            if !(lo_incl && hi_incl) {
                return None;
            }
            bounds.push(Bound::new(Op::Eq, Version::parse(inner.trim())?));
        }
        Some((lo, hi)) => {
            let (lo, hi) = (lo.trim(), hi.trim());
            if !lo.is_empty() {
                let op = if lo_incl { Op::Ge } else { Op::Gt };
                bounds.push(Bound::new(op, Version::parse(lo)?));
            }
            if !hi.is_empty() {
                let op = if hi_incl { Op::Le } else { Op::Lt };
                bounds.push(Bound::new(op, Version::parse(hi)?));
            }
        }
    }
    Some(bounds)
}

fn fabric_term(term: &str) -> Option<Vec<Bound>> {
    if term == "*" {
        return Some(Vec::new());
    }
    for (prefix, op) in [
        (">=", Op::Ge),
        ("<=", Op::Le),
        (">", Op::Gt),
        ("<", Op::Lt),
        ("=", Op::Eq),
    ] {
        if let Some(v) = term.strip_prefix(prefix) {
            return Some(vec![Bound::new(op, Version::parse(v)?)]);
        }
    }
    if let Some(v) = term.strip_prefix('~') {
        let v = Version::parse(v)?;
        let next = v.with_part_bumped(1)?;
        return Some(vec![Bound::new(Op::Ge, v), Bound::new(Op::Lt, next)]);
    }
    if let Some(v) = term.strip_prefix('^') {
        let v = Version::parse(v)?;
        let next = v.with_part_bumped(0)?;
        return Some(vec![Bound::new(Op::Ge, v), Bound::new(Op::Lt, next)]);
    }
    if term.contains(['x', 'X', '*']) {
        return fabric_wildcard(term);
    }
    Some(vec![Bound::new(Op::Eq, Version::parse(term)?)])
}

fn fabric_wildcard(term: &str) -> Option<Vec<Bound>> {
    let is_wild = |p: &str| matches!(p, "x" | "X" | "*");
    let parts: Vec<&str> = term.split('.').collect();
    let fixed = parts.iter().position(|p| is_wild(p))?;
    if !parts[fixed..].iter().all(|p| is_wild(p)) {
        return None;
    }
    if fixed == 0 {
        return Some(Vec::new());
    }
    let low = Version::parse(&parts[..fixed].join("."))?;
    let high = low.with_part_bumped(fixed - 1)?;
    Some(vec![Bound::new(Op::Ge, low), Bound::new(Op::Lt, high)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    const PROBES: [&str; 6] = ["1.20", "1.20.1", "1.21", "1.21.1", "1.21.2", "1.22"];

    fn check(range: &Range, text: &str, expected: [bool; 6]) {
        let got: Vec<bool> = PROBES.iter().map(|p| range.contains(&v(p))).collect();
        assert_eq!(got, expected, "{text}");
    }

    const T: bool = true;
    const F: bool = false;

    #[test]
    fn fabric_predicates() {
        let table: [(&str, [bool; 6]); 11] = [
            ("1.21.1", [F, F, F, T, F, F]),
            (">=1.21", [F, F, T, T, T, T]),
            ("*", [T, T, T, T, T, T]),
            (">=1.21 <=1.21.1", [F, F, T, T, F, F]),
            (">=1.21-", [F, F, T, T, T, T]),
            ("~1.21 <1.21.2", [F, F, T, T, F, F]),
            ("1.20.x", [T, T, F, F, F, F]),
            (">=1.21-beta.2", [F, F, T, T, T, T]),
            ("=1.21.1", [F, F, F, T, F, F]),
            (">1.20.6 <1.21.2", [F, F, T, T, F, F]),
            (">=1.21- <1.21.2-", [F, F, T, T, F, F]),
        ];
        for (text, expected) in table {
            check(&Range::fabric(text).expect(text), text, expected);
        }
    }

    #[test]
    fn fabric_operators() {
        let r = Range::fabric("~1.21").unwrap();
        assert!(r.contains(&v("1.21.5")) && !r.contains(&v("1.22")));
        let r = Range::fabric("^1.21").unwrap();
        assert!(r.contains(&v("1.99")) && !r.contains(&v("2")));
        let r = Range::fabric("1.X").unwrap();
        assert!(r.contains(&v("1.5")) && !r.contains(&v("2.0")));
        let r = Range::fabric("1.20.x").unwrap();
        assert!(r.contains(&v("1.20.6")) && !r.contains(&v("1.21")));
        assert!(Range::fabric("1.1.x.2").is_none());
        assert!(Range::fabric(">=1.x").is_none());
    }

    #[test]
    fn quilt_combinators() {
        let all = Range::all(vec![
            Range::fabric(">=1.20.0").unwrap(),
            Range::fabric("<=1.20.1").unwrap(),
        ])
        .unwrap();
        check(&all, "all", [T, T, F, F, F, F]);
        let any = Range::any(vec![
            Range::fabric("1.20").unwrap(),
            Range::fabric("1.21.1").unwrap(),
        ]);
        check(&any, "any", [T, F, F, T, F, F]);
        let nested = Range::all(vec![any, Range::fabric(">=1.21").unwrap()]).unwrap();
        check(&nested, "nested", [F, F, F, T, F, F]);
        assert!(Range::all(Vec::new()).unwrap().contains(&v("1")));
        assert!(!Range::any(Vec::new()).contains(&v("1")));
    }

    #[test]
    fn all_is_capped() {
        let two = || Range::any(vec![Range::exact(v("1")), Range::exact(v("2"))]);
        assert!(Range::all(vec![two(); 8]).is_some());
        assert!(Range::all(vec![two(); 9]).is_none());
    }

    #[test]
    fn maven_ranges() {
        let table: [(&str, [bool; 6]); 15] = [
            ("[1.21.1]", [F, F, F, T, F, F]),
            ("[1.21,1.21.1]", [F, F, T, T, F, F]),
            ("[1.21,)", [F, F, T, T, T, T]),
            ("[1,)", [T, T, T, T, T, T]),
            ("[1.20,1.21)", [T, T, F, F, F, F]),
            ("[1.16.2, 1.17)", [F; 6]),
            ("[1.16.4],[1.16.5]", [F; 6]),
            ("1.20.1", [F, T, F, F, F, F]),
            ("(,1.20]", [T, F, F, F, F, F]),
            ("[1.17.1,)", [T; 6]),
            ("[1.15, 1.16)", [F; 6]),
            ("[1.16.4]", [F; 6]),
            ("1.12.2", [F; 6]),
            ("[1.21, 1.21.1)", [F, F, T, F, F, F]),
            (" ( 1.20 , 1.21 ] , [1.22] ", [F, T, T, F, F, T]),
        ];
        for (text, expected) in table {
            check(&Range::maven(text).expect(text), text, expected);
        }
    }

    #[test]
    fn maven_union() {
        let r = Range::maven("[1.16.4],[1.16.5]").unwrap();
        assert!(r.contains(&v("1.16.4")) && r.contains(&v("1.16.5")));
        assert!(!r.contains(&v("1.16.3")));
        let r = Range::maven("[1.16.2, 1.17)").unwrap();
        assert!(r.contains(&v("1.16.5")) && !r.contains(&v("1.17")));
    }

    #[test]
    fn java_ranges() {
        for (text, expected) in [(">=17", [F, T, T]), (">=8", [T, T, T]), (">=21", [F, F, T])] {
            let r = Range::fabric(text).unwrap();
            let got: Vec<bool> = ["8", "17", "21"]
                .iter()
                .map(|p| r.contains(&v(p)))
                .collect();
            assert_eq!(got, expected, "{text}");
        }
    }

    #[test]
    fn not_understood() {
        for text in [
            "${mcversion}",
            "24w14a",
            "",
            " ",
            "[1.20",
            ">=",
            "1..2",
            "99999999999999",
            "^99999999999999",
            "[1.20,1.21",
            "[1.20,1.21],",
            "[1.20] [1.21]",
            "(1.20)",
            "[1.20,1.21,1.22]",
            "[a,b]",
            "-1",
        ] {
            assert!(Range::fabric(text).is_none(), "fabric {text:?}");
            assert!(Range::maven(text).is_none(), "maven {text:?}");
        }
        assert!(Range::fabric("~4294967295").is_some());
        assert!(Range::fabric("^4294967295").is_none());
    }

    #[test]
    fn version_parse_compare_display() {
        assert_eq!(v("1.21"), v("1.21.0"));
        assert!(v("1.21") < v("1.21.1"));
        assert!(v("1.9") < v("1.10"));
        assert_eq!(v("1.21.2-").to_string(), "1.21.2");
        assert_eq!(v("1.20.1+build.3").to_string(), "1.20.1");
        assert_eq!(v("1.21-beta.2").to_string(), "1.21");
        assert_eq!(v("17").to_string(), "17");
        assert_eq!(v("1.21.0").to_string(), "1.21.0");
        assert!(Version::parse("1.2a").is_none());
        assert!(Version::parse("+1").is_none());
        assert!(Version::parse("1. 2").is_none());
    }

    #[test]
    fn bounds_lists_versions() {
        let r = Range::maven("[1.21,1.21.1],[1.16.5]").unwrap();
        let got: Vec<String> = r.bounds().map(|b| b.to_string()).collect();
        assert_eq!(got, ["1.21", "1.21.1", "1.16.5"]);
        assert_eq!(Range::fabric("*").unwrap().bounds().count(), 0);
    }

    const SAMPLES: &[&str] = &[
        "1.21.1",
        ">=1.21",
        "*",
        ">=1.21 <=1.21.1",
        ">=1.21-",
        "~1.21 <1.21.2",
        "1.20.x",
        ">=1.21-beta.2",
        "=1.21.1",
        ">1.20.6 <1.21.2",
        ">=1.21- <1.21.2-",
        ">=1.20.0",
        "<=1.20.1",
        ">=17",
        ">=8",
        "[1.21.1]",
        "[1.21,1.21.1]",
        "[1.21,)",
        "[1,)",
        "[1.20,1.21)",
        "[1.16.2, 1.17)",
        "[1.16.4],[1.16.5]",
        "1.20.1",
        "(,1.20]",
        "${mcversion}",
        "24w14a",
        "99999999999999",
        "^1.2",
    ];

    fn exercise(s: &str) {
        let _ = Version::parse(s);
        let probe = v("1.21");
        for r in [Range::fabric(s), Range::maven(s)].into_iter().flatten() {
            let _ = r.contains(&probe);
            let _ = r.bounds().count();
        }
    }

    #[test]
    fn no_panic_on_prefixes() {
        for s in SAMPLES {
            for (i, _) in s.char_indices().chain([(s.len(), ' ')]) {
                exercise(&s[..i]);
                exercise(&s[i..]);
            }
        }
    }

    #[test]
    fn no_panic_on_random_ascii() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        const ALPHABET: &[u8] = b"0123456789..--++xX*<>=~^[](),  $9";
        for _ in 0..500 {
            let len = (next() % 24) as usize;
            let s: String = (0..len)
                .map(|_| {
                    let r = next();
                    if r % 4 == 0 {
                        (0x20 + (r >> 8) % 0x5f) as u8 as char
                    } else {
                        ALPHABET[(r >> 8) as usize % ALPHABET.len()] as char
                    }
                })
                .collect();
            exercise(&s);
        }
    }
}
