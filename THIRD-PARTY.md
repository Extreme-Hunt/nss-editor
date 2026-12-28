# Third-party components

NSS Editor itself is licensed under MIT or Apache-2.0, at your option (`LICENSE-MIT`, `LICENSE-APACHE`).
It contains the parts below, unmodified, under their own licences. The texts are in the `licences` folder.

| Part | Licence | Text |
|---|---|---|
| Rust crates, listed by licence | MIT, Apache-2.0, BSD, ISC, Zlib, BSL-1.0, Unicode-3.0, CC0-1.0 | `crates.txt` |
| Rust standard library | MIT or Apache-2.0, with parts under others | `rust-standard-library.html` |
| MinGW-w64 runtime | Public domain and permissive licences | `mingw-w64-runtime.txt`, `winpthreads.txt` |
| GCC runtime library (libgcc) | GPL-3.0 with the GCC Runtime Library Exception | `gcc-runtime-exception.txt`, `gpl-3.0.txt` |
| Ubuntu Light font | Ubuntu Font Licence 1.0 | `ubuntu-font-licence.txt` |
| Hack font | MIT, with the Bitstream Vera licence | `hack.txt` |
| egui's icon glyphs, from emoji-icon-font | MIT | `emoji-icon-font.txt` |
| The installer's dialogs and helper (WiX Toolset 5) | MS-RL | `wix.txt` |

The source code also holds files of others for its tests, which are not in the app, each with its licence beside it. In
`crates/nss-syntax/tests/fixtures`, `upstream` is the config that comes with Nilesoft Shell (MIT, Copyright (c) 2024
Nilesoft), and parts of `user` are derived from it. The themes in `user/themes` are changed copies of
[Catppuccin for Nilesoft Shell](https://github.com/catppuccin/nilesoft-shell) (MIT, Copyright (c) 2021 Catppuccin).

The packaging in `packaging/windows` and `xtask` is adapted from ReasonCraft, and parts of that from WordCraft
(<https://github.com/storytold/wordcraft>), used under MIT OR Apache-2.0; each file says so. WordCraft's NOTICE reads:

> WordCraft
> Copyright (c) 2026 ArtCraft Team and the WordCraft contributors.
> Licensed under the MIT License or the Apache License, Version 2.0, at your option
> (LICENSE-MIT, LICENSE-APACHE).

NSS Editor is not affiliated with Nilesoft. It reads a Nilesoft Shell install when there is one and contains none of it.
