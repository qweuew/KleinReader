# Klein Reader

<img src="assets/icon/folio.png" alt="Klein Reader purple glass book icon" width="104">

A compact, portable PDF and Word viewer for Windows, built in Rust. Read, search and navigate documents without an editor getting in the way.

![Klein Reader – live HyperGlass, floating settings and violet accent](docs/hyperglass-desktop.png)

*Live Windows screenshot supplied by the project owner: real desktop HyperGlass, edge refraction and floating settings with a violet accent. Background artwork is shown for demonstration only; it is not bundled with the application or covered by its source-code license.*

## Features

- PDF viewing powered by PDFium, with coherent page previews and clean tile replacement at high zoom.
- Multiple tabs, page thumbnails and outlines, fit-to-width/page, two-page layout, cursor-centred zoom and scrolling.
- Search, text selection and copying, page navigation, presentation mode, printing and Markdown export where the PDF has a usable text layer.
- DOC/DOCX preview via local Microsoft Word-to-PDF export, preserving the original file and layout.
- Dark, Light, Sepia, and GPU HyperGlass themes. Glass uses the real underlying desktop backdrop and in-window popup blur/refraction where supported.
- Independent accent colour: theme default, current Windows accent (read-only), eight presets, or any six-digit HEX value; choice saved locally.
- Floating Find/Settings panels that do not resize or re-centre the document.
- Portable; no installation, file associations, auto-start, or upstream auto-update.

<details>
<summary>More theme screenshots</summary>

![Klein Reader – Glass and violet accent](docs/glass-violet.png)

*Offscreen GPU render with a synthetic demonstration PDF.*

![Light with violet accent](docs/light-violet.png)

![Sepia with teal accent](docs/sepia-teal.png)

</details>

## Getting started

Download the matching Windows x64 portable ZIP from Releases when available. Extract the whole archive into a writable folder and start **KleinReader.exe**; keep pdfium.dll alongside it. You can open PDF files through the file picker, drag and drop, or pass paths on the command line. For tabs, use the + or Ctrl+O.

Settings are available via the gear icon or Ctrl+Comma. Ctrl+F searches, Ctrl+W closes the tab, Ctrl+Tab switches tabs, Ctrl++/− changes zoom and Ctrl+1 fits width. Ctrl+2 fits page. F5 starts a presentation.

**Requirements:** 64-bit Windows 10/11; Windows 11 with compatible DirectX GPU and Desktop Window Manager is recommended for HyperGlass. The current build was exercised on Windows 11, not every Windows/driver combination. A styled glass fallback is available if native effects cannot start. Microsoft Word must be installed locally for DOC/DOCX; it is not included. PDF viewing does not need Word. The app is a viewer, not a document editor, OCR engine, or a substitute for a fully sandboxed PDF viewer.

## Privacy and safety

- Documents and their conversion cache remain local. No reader telemetry or document upload is implemented. An explicitly clicked external link can open your browser. Microsoft Word is independent software and follows its own configuration/security policies.
- reader-data/ next to the executable is created as needed. It can contain remembered local document paths/positions, converted PDF copies of Word files, and the program's own compiled shaders (shader-cache, safe to delete). The Remember Places switch and Clear button manage reading history. For a portable copy to share, share the original ZIP, not your used application folder. Word cache can be cleared after closing the reader.
- Glass uses local Windows graphics capture / GPU composition for the visual backdrop (may show a capture indicator). Captured pixels are used as transient shader input, not intentionally saved by the runtime or transmitted. If you prefer no desktop capture, choose Dark, Light or Sepia.
- Word conversion uses a newly isolated, hidden Word COM instance, opens read-only, disables macros for that automation instance, and avoids closing an existing Word session. It may fail if an isolated instance cannot be verified or a protected/password prompt is required. Treat unknown PDF and Office files as untrusted.
- This is an unsigned early public release; inspect source, verify the published SHA-256 and use your normal security software. No security or malware-free guarantee is implied. Do not disable Defender or bypass warnings.

## Build from source (Windows x64)

Install the official [Rust toolchain](https://rustup.rs/) and the Windows GNU host toolchain used by this release:

~~~powershell
rustup toolchain install 1.97.1-x86_64-pc-windows-gnu
~~~

In the source directory, download the pinned [official PDFium binary archive](https://github.com/bblanchon/pdfium-binaries/releases/tag/chromium%2F7881) with the checksum-verifying helper:

~~~powershell
.\scripts\fetch-pdfium.ps1
.\scripts\build-release.ps1
~~~

The build uses Cargo's locked dependencies, the checked-in MIT/Apache renderer patches, and GNU x64. If Rust's self-contained linker is unavailable, install a trusted MinGW-w64 x64 toolchain (for example official MSYS2 packages appropriate to your target) and put the required linker in PATH. The executable is generated under target/x86_64-pc-windows-gnu/release/folio.exe; the script stages a fresh dist/KleinReader/ with the renamed EXE, PDFium and notices. Folio is the inherited internal crate/binary name; V10 is the branded Klein Reader Windows release designation. The Windows build also requires MinGW-w64 windres for the executable icon.

To run headless fixture tests after fetching PDFium:

~~~powershell
$env:ICED_TEST_BACKEND = "tiny-skia"
cargo test --release --locked --target x86_64-pc-windows-gnu
~~~

For actual offscreen GPU validation, see [docs/TESTING.md](docs/TESTING.md). No private documents are required.

## Credits and license

Klein Reader is a modified MIT-licensed distribution of [Folio](https://github.com/Dethon/folio) by Francisco Crespo. Native HyperGlass is adapted from the MIT [RustyFiles rf-glass](https://github.com/gelenmedya/rustyfiles) by Ozer Guzel (gelenmedya). Thanks to Iced, wgpu, PDFium and all dependency maintainers. Original authors retain their copyrights; this is not an official Folio or RustyFiles release. See [LICENSE](LICENSE), [LICENSES.md](LICENSES.md), and licenses/ for provenance and notices.

## Русский

Klein Reader — компактная портативная читалка PDF и Word для Windows: вкладки, поиск, масштабирование, навигация, четыре темы и независимый цвет акцента. Распакуйте архив целиком и запустите KleinReader.exe. Для DOC/DOCX необходим установленный Microsoft Word; PDF открываются без него. HyperGlass работает на совместимом GPU и использует локальный захват фона, остальные темы — без него. Настройки и кэш хранятся рядом с программой. Исходники открыты; проект основан на Folio и MIT-движке HyperGlass из RustyFiles. Приложение не подписано, используйте контрольные суммы и штатную защиту Windows.
