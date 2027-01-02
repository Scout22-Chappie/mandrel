//! Standalone entry point. Only integer-capable modules participate in this build.
#[path = "../adapter.rs"]
pub mod adapter;
#[path = "../bevel.rs"]
pub mod bevel;
#[path = "../d3d.rs"]
pub mod d3d;
#[path = "../digest.rs"]
mod digest;
#[path = "../error.rs"]
pub mod error;
#[path = "../fixed.rs"]
pub mod fixed;
#[path = "../integer/mod.rs"]
mod integer;
#[path = "../lathe.rs"]
pub mod lathe;
#[path = "../parametric.rs"]
pub mod parametric;
#[path = "../perf.rs"]
mod perf;
#[path = "../relief.rs"]
pub mod relief;
#[path = "../resolve.rs"]
pub mod resolve;
#[path = "../shader_cache.rs"]
mod shader_cache;
#[path = "../stock.rs"]
pub mod stock;
#[path = "../texel.rs"]
pub mod texel;
#[path = "../texture_stats.rs"]
mod texture_stats;

fn main() -> std::process::ExitCode {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match integer::run(&args) {
        Ok(v) => {
            println!("{v}");
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{{\"error\":{}}}", integer::error_value(e));
            std::process::ExitCode::FAILURE
        }
    }
}

// The standalone wire format has integral dimensions in nanometres.
impl<'de> serde::Deserialize<'de> for fixed::Q {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        i64::deserialize(d).map(fixed::q)
    }
}
