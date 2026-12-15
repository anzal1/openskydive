//! Headless renders of every state. No window opens:
//! `cargo run -p osd-overlay --example specimen -- --scene waiting --size 520x340 --scale 3 --snap out.png`

fn main() {
    rune::run(osd_overlay::specimen::spec());
}
