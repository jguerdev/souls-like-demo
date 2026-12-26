use ashbound::telemetry::RunConfig;
use ashbound::{build_headless_app, build_windowed_app};

/// Parses CLI flags and launches either the headless simulation or full windowed Bevy app.
fn main() {
    let config = RunConfig::parse_from_args(std::env::args().skip(1));
    let mut app = if config.headless {
        build_headless_app(config)
    } else {
        build_windowed_app(config)
    };
    app.run();
}
