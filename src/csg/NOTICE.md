# Boolean kernel

Derived from [golf_boolmesh 0.3.0](https://crates.io/crates/golf_boolmesh/0.3.0) by Saki Komikado and contributors. See each file for its copyright and [MPL 2.0](LICENSE) for the license. The modified source is in this directory.

Mandrel uses the serial triangle kernel. Changes include signed fixed-point arithmetic, explicit treatment of zero divisors and deleted vertices, integer spatial indexing, module integration and tests. The original crate's optional parallel and diagnostic configurations are not part of this module.
