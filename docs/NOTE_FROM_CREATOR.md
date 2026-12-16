# A Note from the Creator / Nota del Creador

> **Thank you for using, testing, or reading CHL (Chromatic Hardware Library).**  
> **Gracias por usar, probar o revisar CHL (Chromatic Hardware Library).**

---

## English

First of all, **please forgive any bugs, rough edges, or hardware quirks** you may encounter while using CHL.

I want to be completely transparent with the community: **I am a solo developer building this project with the help of AI.** I am not a large engineering team with dozens of test rigs, oscilloscopes, and every motherboard, laptop, AMD Ryzen, Intel Arc, or NVIDIA RTX generation on a desk. CHL has been built piece by piece, tested on real hardware whenever available, audited iteratively, and improved through patience and feedback.

Because hardware telemetry across Windows and Linux is vast (different ACPI tables, driver versions, OEM firmware, NVMe controllers, and vendor APIs), **some hardware combinations may expose unexpected behavior or missing sensors.** Whenever CHL cannot reliably read something, it tries hard to report `Unavailable` or `Unsupported` rather than guessing or crashing—but bugs can still happen.

If something fails, behaves strangely, or shows wrong numbers on your PC:
1. You can run the built-in anonymized hardware dumper:
   ```sh
   cargo run --example dump_hardware
   ```
2. Please open an Issue on [GitHub](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/issues) with that output. Every single report helps make CHL more trustworthy for everyone.

**Thank you genuinely for giving CHL a chance, for reading the code, and for trusting a small independent Rust library.** ❤️

— **Chromatic Studios - Gael Graff**

---

## Español

Antes que nada, **te pido disculpas si encontrás algún fallo, bug o comportamiento raro** en tu PC al usar CHL.

Quiero ser totalmente transparente con quien use esta librería: **soy un solo programador desarrollando CHL con ayuda de IA.** No soy un equipo enorme con un laboratorio lleno de placas madre, notebooks, distintos procesadores Ryzen/Intel y gráficas NVIDIA/AMD/Intel Arc para probar cada combinación física. CHL se fue construyendo paso a paso, probando todo lo posible en hardware real, auditando errores y midiendo rendimiento real para que sea liviano y honesto.

El mundo del hardware en Windows y Linux es gigante (cada fabricante, BIOS, controlador NVMe o driver tiene sus mañas), así que **es posible que en alguna PC falte algún sensor o aparezca algún detalle inesperado.** La regla de CHL es no inventar datos ni crashear si algo falla, pero los errores siempre pueden pasar.

Si encontrás un bug o un dato que no cierra en tu máquina:
1. Podés correr el diagnóstico anónimo incluido en el repo:
   ```sh
   cargo run --example dump_hardware
   ```
2. Y compartirlo en los [Issues de GitHub](https://github.com/ChromaticStudios/Chromatic-Hardware-Library/issues). Cada reporte real ayuda muchísimo a mejorar la librería.

**Muchas gracias de verdad por usar, probar y apoyar a CHL.** ❤️

— **Chromatic Studios - Gael Graff**
