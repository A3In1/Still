//! Opens each photo the way the app does and prints its size and corner colours, to check that
//! portrait photos come out upright. `cargo run --example decode_check -- FILE...`
fn main() {
    for path in std::env::args().skip(1) {
        let file = std::path::Path::new(&path);
        for edge in [None, Some(1600), Some(400)] {
            match still_lib::media::decode::open_oriented(file, edge) {
                Ok(image) => {
                    let image = image.to_rgb8();
                    let (w, h) = image.dimensions();
                    let at = |x: u32, y: u32| image.get_pixel(x, y).0;
                    println!(
                        "{path} edge={edge:?}: {w}x{h} top-left={:?} top-right={:?} bottom-left={:?} bottom-right={:?}",
                        at(w / 20, h / 20), at(w - w / 20, h / 20), at(w / 20, h - h / 20), at(w - w / 20, h - h / 20)
                    );
                }
                Err(error) => println!("{path} edge={edge:?}: could not open: {error}"),
            }
        }
    }
}
