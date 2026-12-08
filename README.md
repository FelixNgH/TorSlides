<p align="center"><img src="docs/logo.png" alt="TorSlides" width="120"></p>
<h1 align="center">TorSlides</h1>
<p align="center">
  <a href="https://github.com/FelixNgH/TorSlides/releases/latest"><img src="https://raw.githubusercontent.com/FelixNgH/TorSlides/badges/release.svg" alt="Release"></a>
  <a href="https://github.com/FelixNgH/TorSlides/releases"><img src="https://raw.githubusercontent.com/FelixNgH/TorSlides/badges/downloads.svg" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/platform-Windows-blue" alt="Platform">
  <a href="https://discord.gg/GMQYM59rAt"><img src="https://img.shields.io/badge/Discord-join-5865F2" alt="Discord"></a>
</p>

Turn a PDF drawing set into a presentation in minutes. Drag pages from your PDF onto slides,
crop and mark them up, then present full screen — no PowerPoint, no account, no internet.

![TorSlides](docs/screenshot.png)

- **Drag & drop PDF pages** onto slides, resize and crop — always re-rendered sharp from the original PDF.
- **Markup**: pen, highlight, line, arrow, frame, ellipse, cloud, text, notes.
- **Present** full screen with transitions (Slide, Zoom, Fade, Cube) and Ken Burns pan.
- **Export** to PDF, PNG or JPEG.
- **Portable & free** — unzip and run, nothing to install, your files stay on your computer.

## Download
Get the latest `TorSlides-…-portable-win64.zip` from [Releases](https://github.com/FelixNgH/TorSlides/releases/latest),
unzip, and run `torreader-slides.exe`. Windows 10/11, 64-bit.

## Source code
This repository publishes the application shell: the UI and app (`app/`), the document model
(`crates/core`) and assets, MIT licensed ([LICENSE](LICENSE)). The page renderer (`crates/render`)
and the exporter (`crates/export`) are closed, so the workspace does not build on its own — use the
free binaries from [Releases](https://github.com/FelixNgH/TorSlides/releases/latest).
The published source is the latest preserved tree (0.1.x); the 0.1.1 binary includes small fixes
made on a build machine that is no longer available.

## Feedback
Bugs and ideas: [TorReader Discord](https://discord.gg/GMQYM59rAt) → **#feedback-slides**.

By **Felix Nguyen Huy ([@FelixNgH](https://github.com/FelixNgH))** · [torreader.cloud](https://torreader.cloud) · © 2026 Torreader.cloud. Free to use. Third-party components: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) (PDFium BSD-3-Clause, Slint Royalty-Free — Made with Slint).
