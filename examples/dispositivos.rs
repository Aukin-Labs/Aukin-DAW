//! `cargo run --example dispositivos`: canales que Windows ofrece en cada salida.
fn main() {
    for (name, channels, rate) in aukin_daw::engine::describe_devices() {
        println!("{channels} canales, {rate} Hz - {name}");
    }
}
