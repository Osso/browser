//! Lists WebKit's runtime features whose identifier or name matches the
//! arguments (case-insensitive), with status and default state.
//!
//!     cargo run --example features -- gpu webgl canvas media

use wpe_webkit::Settings;

fn main() {
    let filters: Vec<String> = std::env::args().skip(1).map(|a| a.to_lowercase()).collect();
    let settings = Settings::new();
    let features = Settings::all_features().expect("feature list");
    for index in 0..features.length() {
        let Some(feature) = features.get(index) else {
            continue;
        };
        let identifier = feature.identifier().unwrap_or_default();
        let name = feature.name().unwrap_or_default();
        let haystack = format!("{identifier} {name}").to_lowercase();
        if !filters.is_empty() && !filters.iter().any(|f| haystack.contains(f)) {
            continue;
        }
        println!(
            "{identifier:45} {:?} enabled={} default={} | {name}",
            feature.status(),
            settings.is_feature_enabled(&feature),
            feature.is_default_value(),
        );
    }
    println!(
        "settings: webgl={} 2d-canvas-acceleration={} media={}",
        settings.enables_webgl(),
        settings.enables_2d_canvas_acceleration(),
        settings.enables_media(),
    );
}
