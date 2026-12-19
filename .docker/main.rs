//! Stands in for the real `main.rs`, so that Docker caches the dependencies in a layer of their own.

fn main() {
    panic!("this is the stand-in for the real main.rs: cargo didn't rebuild it")
}
