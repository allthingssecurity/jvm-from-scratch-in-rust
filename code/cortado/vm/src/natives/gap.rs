//! Chapter 20's gap list: which of the natives HotSpot bound for a
//! program cortado has a Rust function for. code/ch20-spring/gap.sh
//! makes the list on a VM with the JDK and runs this test on it.

#[test]
#[ignore = "needs the list code/ch20-spring/gap.sh makes"]
fn native_gap() {
    let Ok(path) = std::env::var("NATIVES_FILE") else {
        return;
    };
    let text = std::fs::read_to_string(path).expect("the list");
    let (mut have, mut missing) = (0, 0);
    for line in text.lines() {
        let mut p = line.split(' ');
        let (Some(c), Some(n), Some(d)) = (p.next(), p.next(), p.next()) else {
            continue;
        };
        // "registered" (a registerNatives table) or "linked" (called).
        let kind = p.next().unwrap_or("");
        if super::lookup(c, n, d).is_some() {
            println!("have {c}.{n}{d} {kind}");
            have += 1;
        } else {
            println!("MISSING {c}.{n}{d} {kind}");
            missing += 1;
        }
    }
    println!("gap: cortado has {have}, misses {missing}");
}
