const LIBRARIES: [&str; 4] = ["libavformat", "libavcodec", "libavutil", "libswscale"];

fn main() {
    let mut build = cc::Build::new();
    for library in LIBRARIES {
        let config = pkg_config::Config::new().cargo_metadata(false).probe(library).expect("FFmpeg development libraries are required");
        for path in config.include_paths {
            build.include(path);
        }
    }
    build.file("src/decoder.c").warnings(true).compile("brackhorn_video_decoder");
    // Said after the decoder, so they come after it on the linker's line too: with --as-needed one that comes first is dropped as unused.
    for library in LIBRARIES {
        pkg_config::Config::new().probe(library).expect("FFmpeg development libraries are required");
    }
    println!("cargo:rerun-if-changed=src/decoder.c");
}
