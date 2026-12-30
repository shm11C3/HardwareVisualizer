# hardviz-product-analytics

Tauri-independent Product Analytics crate for HardwareVisualizer.

`hardviz-product-analytics` (library name `hardviz_product_analytics`) decides
what Product Analytics may record and sends it
([ADR 0028](../../../docs/adr/0028-opt-in-product-analytics.md),
[design](../../../docs/design/product-analytics.md)). It is a feature crate
under [ADR 0033](../../../docs/adr/0033-split-core-into-base-and-feature-crates.md),
because only the upload needs `reqwest` and `rustls`.

It holds the consent section of the settings and its transitions, the event and
State Flag vocabulary, the daily counters, the sealed batches, the transport and
the flush loop. The contract examples that it shares with the Worker are in
`src/examples/`.

An interface of the product supplies the rest through `Ports`: where settings
are stored, which hardware and database are in use, the clock, the transport and
the app version that a batch carries.

## Tests

```bash
cargo nextest run -p hardviz-product-analytics
```
