//! Small jimage files to start the jimage fuzzer from, written the way
//! jlink writes lib/modules (the same writer as the jimage crate's
//! tests): a string table, attribute streams, a perfect hash.
use jimage::{HASH_MULTIPLIER, MAGIC, hash};

/// The parts of `/module/parent/base.extension`.
fn split(name: &str) -> (&str, &str, &str, &str) {
    let rest = name.strip_prefix('/').unwrap_or(name);
    let (module, rest) = rest.split_once('/').unwrap_or(("", rest));
    let (parent, file) = rest.rsplit_once('/').unwrap_or(("", rest));
    let (base, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    (module, parent, base, ext)
}

/// Writes an image of these resources the way the JDK's jlink does: a
/// string table that starts with the empty string, attribute streams, and
/// a perfect hash where colliding names get a seed of their own.
pub fn image(resources: &[(&str, &[u8])], big: bool) -> Vec<u8> {
    let mut strings = vec![0u8];
    let mut intern = |s: &str| -> u64 {
        if s.is_empty() {
            return 0;
        }
        let at = strings.len() as u64;
        strings.extend(s.as_bytes());
        strings.push(0);
        at
    };
    // Offset 0 of the location data means "no location": start with an
    // empty stream.
    let mut locations = vec![0u8];
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for (name, bytes) in resources {
        let (m, p, b, e) = split(name);
        let attrs = [
            (1, intern(m)),
            (2, intern(p)),
            (3, intern(b)),
            (4, intern(e)),
            (5, data.len() as u64),
            (7, bytes.len() as u64),
        ];
        offsets.push(locations.len() as u32);
        for (kind, v) in attrs.into_iter().filter(|a| a.1 != 0 || a.0 == 7) {
            let n = (8 - v.leading_zeros() as usize / 8).max(1);
            locations.push((kind << 3) | (n as u8 - 1));
            locations.extend(&v.to_be_bytes()[8 - n..]);
        }
        locations.push(0);
        data.extend(*bytes);
    }
    let n = resources.len() as u32;
    let mut redirect = vec![0i32; n as usize];
    let mut slot: Vec<Option<usize>> = vec![None; n as usize];
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); n as usize];
    for (i, (name, _)) in resources.iter().enumerate() {
        buckets[(hash(name, HASH_MULTIPLIER) % n) as usize].push(i);
    }
    let mut order: Vec<usize> = (0..n as usize).collect();
    order.sort_by_key(|&b| std::cmp::Reverse(buckets[b].len()));
    for b in order {
        match buckets[b].len() {
            0 => {}
            1 => {
                let free = slot.iter().position(Option::is_none).unwrap();
                slot[free] = Some(buckets[b][0]);
                redirect[b] = -1 - free as i32;
            }
            _ => {
                for seed in 1.. {
                    let at: Vec<usize> = buckets[b]
                        .iter()
                        .map(|&i| (hash(resources[i].0, seed) % n) as usize)
                        .collect();
                    let mut sorted = at.clone();
                    sorted.sort();
                    sorted.dedup();
                    if sorted.len() == at.len()
                        && at.iter().all(|&s| slot[s].is_none())
                    {
                        for (&s, &i) in at.iter().zip(&buckets[b]) {
                            slot[s] = Some(i);
                        }
                        redirect[b] = seed as i32;
                        break;
                    }
                }
            }
        }
    }
    let word = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut out = Vec::new();
    let header = [
        MAGIC,
        1 << 16,
        0,
        n,
        n,
        locations.len() as u32,
        strings.len() as u32,
    ];
    header.iter().for_each(|&v| out.extend(word(v)));
    redirect.iter().for_each(|&r| out.extend(word(r as u32)));
    slot.iter()
        .for_each(|s| out.extend(word(s.map_or(0, |i| offsets[i]))));
    out.extend(&locations);
    out.extend(&strings);
    out.extend(&data);
    out
}

/// Images of 1 to 40 resources, in both byte orders.
pub fn seeds() -> Vec<Vec<u8>> {
    let names = [
        "/java.base/java/lang/Object.class",
        "/java.base/java/lang/String.class",
        "/java.base/module-info.class",
        "/java.base/java/util/List.class",
        "/jdk.zipfs/jdk/nio/zipfs/ZipFileSystem.class",
        "/java.base/META-INF/services/x",
        "/modules/java.base/java",
        "/packages/java.lang/java.base",
        "README",
    ];
    let mut v = Vec::new();
    for n in [1, 3, 9, 40] {
        let owned: Vec<(String, Vec<u8>)> = (0..n)
            .map(|i| {
                let name = names[i % names.len()];
                let name = if i < names.len() {
                    name.to_string()
                } else {
                    format!("{name}{i}")
                };
                (name, vec![i as u8; i % 7])
            })
            .collect();
        let r: Vec<(&str, &[u8])> =
            owned.iter().map(|(a, b)| (a.as_str(), &b[..])).collect();
        v.push(image(&r, false));
        v.push(image(&r, true));
    }
    v
}
