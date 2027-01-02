# Credits

**Brackhorn Desktop is based on [Lumen](https://gitea.com/slycat555/lumen)** by slycat555, a desktop written in Rust, taken at commit
`aec87d8e589746c367214c1c3d858971ed5a3746` (November 14, 2026). Lumen is licensed under the GNU General Public License, version 3 or later, and so is
Brackhorn Desktop: see `LICENSE`. Thank you, slycat555.

What was changed from Lumen: this repository's history, commit by commit, from December 30, 2026 on. Left out: Lumen's own Linux
distribution (`distro`), its installer and its updater.

Also used:

- [Smithay](https://github.com/Smithay/smithay), the toolkit under the window manager (MIT)
- [Spellbook](https://github.com/helix-editor/spellbook), spelling with Hunspell's dictionaries, in Notepad (MPL-2.0)
- Inter and JetBrains Mono, the fonts in `assets/fonts`, under the SIL Open Font License (their licenses are beside them)
- The words the on-screen keyboard suggests (`assets/words`): the most used ones from [FrequencyWords](https://github.com/hermitdave/FrequencyWords)
  by Hermit Dave (OpenSubtitles 2018), under CC BY-SA 4.0
- [msi](https://github.com/mdsteele/rust-msi), [cfb](https://github.com/mdsteele/rust-cfb) and [cab](https://github.com/mdsteele/rust-cab) by Matthew D. Steele, for
  reading Windows installers (MIT)
- The other Rust crates in `Cargo.lock`, each under its own license
