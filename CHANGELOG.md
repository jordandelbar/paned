# Changelog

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
