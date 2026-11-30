//! Native methods: Java methods declared `native` whose body is Rust.
//!
//! Until chapter 10 boots java.base, a program has no System.out. It
//! prints through `Out`, a class of our own whose `println` methods are
//! native (code/ch04-interpreter/java/standin/Out.java); for HotSpot the
//! same class is written in Java on top of System.out. Chapter 10 replaces
//! this table with the natives java.base needs, in the order it needs them.
use crate::abort::Abort;
use crate::runtime::Vm;
use classfile::jfmt;

/// A native method gets the VM and its argument slots, and returns its
/// value in a slot (ignored for a void method).
pub type Native = fn(&mut Vm, &[u64]) -> Result<u64, Abort>;

/// The Rust function behind `class.name descriptor`, if there is one.
pub fn lookup(class: &str, name: &str, desc: &str) -> Option<Native> {
    let f: Native = match (class, name, desc) {
        ("Out", "println", "(I)V") => |_, a| {
            println!("{}", a[0] as i32);
            Ok(0)
        },
        ("Out", "println", "(J)V") => |_, a| {
            println!("{}", a[0] as i64);
            Ok(0)
        },
        // Java prints floats and doubles its own way (Float.toString);
        // jfmt does the same, as cjavap needs it for constants.
        ("Out", "println", "(F)V") => |_, a| {
            println!("{}", jfmt::float(f32::from_bits(a[0] as u32)));
            Ok(0)
        },
        ("Out", "println", "(D)V") => |_, a| {
            println!("{}", jfmt::double(f64::from_bits(a[0])));
            Ok(0)
        },
        ("Out", "println", "(Z)V") => |_, a| {
            println!("{}", a[0] as i32 != 0);
            Ok(0)
        },
        ("Out", "println", "(C)V") => |_, a| {
            let c = char::from_u32(u32::from(a[0] as u16)).unwrap_or('?');
            println!("{c}");
            Ok(0)
        },
        _ => return None,
    };
    Some(f)
}
