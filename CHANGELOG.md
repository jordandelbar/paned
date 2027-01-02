# Changelog

## [0.3.0](https://github.com/jordandelbar/paned/compare/v0.2.0...v0.3.0) (2027-01-02)


### Features

* add md preview shortcut ([#19](https://github.com/jordandelbar/paned/issues/19)) ([54bea35](https://github.com/jordandelbar/paned/commit/54bea35346c04f019e59305ec3f1784f39310c38))
* ask agents about the selected code and read their answers next to it ([#15](https://github.com/jordandelbar/paned/issues/15)) ([574b39b](https://github.com/jordandelbar/paned/commit/574b39b92df55a77afb0ab6eb446dcae24fa37c9))
* delete discussions with :forget ([#29](https://github.com/jordandelbar/paned/issues/29)) ([5c8fb7f](https://github.com/jordandelbar/paned/commit/5c8fb7f42a0b4cafb0dd801775616de3f5855d7e))
* filter and list the files on a page with changes ([#26](https://github.com/jordandelbar/paned/issues/26)) ([5b36b5a](https://github.com/jordandelbar/paned/commit/5b36b5a3cc3ea625cd471cc72faae38a720ce550))
* keep discussions after a restart ([#28](https://github.com/jordandelbar/paned/issues/28)) ([646069b](https://github.com/jordandelbar/paned/commit/646069b470477c31edaad9f8381f70426e1fa730))
* keep the page with all changes up to date ([#13](https://github.com/jordandelbar/paned/issues/13)) ([297b58c](https://github.com/jordandelbar/paned/commit/297b58c877652cb778ae593b87f8bcb5cca93bb6))
* let pi, antigravity and vibe answer next to the code ([#27](https://github.com/jordandelbar/paned/issues/27)) ([8a52f04](https://github.com/jordandelbar/paned/commit/8a52f04be5bf11c6dbddf06debfe5594e0b49d5f))
* send a discussion along with a comment ([#24](https://github.com/jordandelbar/paned/issues/24)) ([a9acdd9](https://github.com/jordandelbar/paned/commit/a9acdd90029952b9689c904a8b421722cd302d5f))
* send comments and questions to agents in tmux ([#22](https://github.com/jordandelbar/paned/issues/22)) ([184f79e](https://github.com/jordandelbar/paned/commit/184f79e8c7eaaa908f12d79c2e9258c0e58446fc))
* show every picker in the same box ([#23](https://github.com/jordandelbar/paned/issues/23)) ([49df21c](https://github.com/jordandelbar/paned/commit/49df21cdfe4bfe7f4ab59e7289044412b57dc7bb))
* show everything that changed since main or any commit ([#16](https://github.com/jordandelbar/paned/issues/16)) ([1d902a7](https://github.com/jordandelbar/paned/commit/1d902a740b20f09c155b9ca7893ee95b58f4f137))
* show the icon on the welcome screen ([#25](https://github.com/jordandelbar/paned/issues/25)) ([4ba2428](https://github.com/jordandelbar/paned/commit/4ba2428bb79d0b037d3cf7e1edb9a36aaf686b17))


### Bug Fixes

* bring back unsaved edits of every file after a restart ([#34](https://github.com/jordandelbar/paned/issues/34)) ([3f7d7c7](https://github.com/jordandelbar/paned/commit/3f7d7c7cbd57ef68eb41c11981a7938b2954ae69))
* delete the sockets of killed processes ([#30](https://github.com/jordandelbar/paned/issues/30)) ([b81e000](https://github.com/jordandelbar/paned/commit/b81e000b50f044abefa1e370df756904d77d503a))
* keep discussions on removed lines visible in the file ([#31](https://github.com/jordandelbar/paned/issues/31)) ([92abc85](https://github.com/jordandelbar/paned/commit/92abc85842334d612194ef7f08a537fd292953cf))
* release tar.gz archives, which unpack without xz ([#32](https://github.com/jordandelbar/paned/issues/32)) ([b8ed515](https://github.com/jordandelbar/paned/commit/b8ed5158a8580681467835ba3e29aa333a21e563))
* show changes that come in while the page with them opens ([#35](https://github.com/jordandelbar/paned/issues/35)) ([466c2f1](https://github.com/jordandelbar/paned/commit/466c2f1a7e458f3d30d7971d84bcb4c939ffc111))

## [0.2.0](https://github.com/jordandelbar/paned/compare/v0.1.0...v0.2.0) (2026-12-31)


### Features

* add :e/:o command with path completion and :e! reload ([#3](https://github.com/jordandelbar/paned/issues/3)) ([6108db2](https://github.com/jordandelbar/paned/commit/6108db2b9e17cdd68416c1782d5672c2fc98a61f))
* add read-only diff viewer (--diff and --send-diff) ([#9](https://github.com/jordandelbar/paned/issues/9)) ([6a036df](https://github.com/jordandelbar/paned/commit/6a036df501b69b260445d5726cebc0eaa7f2b7cc))
* detect light terminals for system theme mode ([#4](https://github.com/jordandelbar/paned/issues/4)) ([0639f4b](https://github.com/jordandelbar/paned/commit/0639f4bce80d66ed8be9c01faf02c20338b7f162))
* enforce Zed project trust with :trust and --trust ([#2](https://github.com/jordandelbar/paned/issues/2)) ([e28a802](https://github.com/jordandelbar/paned/commit/e28a802beb23d4d8ca665cd077c29d2dde9b07e8))
* highlight changed words inside modified diff hunks ([#8](https://github.com/jordandelbar/paned/issues/8)) ([5a2ea02](https://github.com/jordandelbar/paned/commit/5a2ea0267cba8a2834a65278123ad55dea6e9fa8))
* release builds for Linux on ARM and for macOS ([#12](https://github.com/jordandelbar/paned/issues/12)) ([fe584f3](https://github.com/jordandelbar/paned/commit/fe584f345007ee4a30a5601f9198209af95a7c38))
* show references on one page ([165ffbd](https://github.com/jordandelbar/paned/commit/165ffbd487f809d6574b95eac776f718cb09a3c8))
* toggle inlay hints with space i ([a2e09eb](https://github.com/jordandelbar/paned/commit/a2e09ebad45d963d65cbf86f07f69132ce66ca04))


### Bug Fixes

* keep unsaved edits and comments with the real file behind a symlink ([#11](https://github.com/jordandelbar/paned/issues/11)) ([2e99d8c](https://github.com/jordandelbar/paned/commit/2e99d8c479fd47b5dcbf9852634071a8e92394ab))
* reuse open loose-file buffers in project search and file open ([#5](https://github.com/jordandelbar/paned/issues/5)) ([c759ffc](https://github.com/jordandelbar/paned/commit/c759ffca05b7ef8f0204144c86cf2e3afdf5cab9))
* treat a file and its symlinks as one in project search and file open ([#6](https://github.com/jordandelbar/paned/issues/6)) ([fee4679](https://github.com/jordandelbar/paned/commit/fee467928401f95317e03ec98ec8772334b4dc07))


### Refactor

* consolidate file identity, sessions, search, tabs and commands ([#10](https://github.com/jordandelbar/paned/issues/10)) ([a4a0eb2](https://github.com/jordandelbar/paned/commit/a4a0eb2900644fea22c35211dc73eb814efaf66b))
