# Changelog

## [0.2.0](https://github.com/KelvinChung2000/fasm-toolkit/compare/v0.1.3...v0.2.0) (2026-12-25)


### Features

* parse and write FASM with a Rust crate ([#25](https://github.com/KelvinChung2000/fasm-toolkit/issues/25)) ([56f3ab7](https://github.com/KelvinChung2000/fasm-toolkit/commit/56f3ab75180afb686d694ef6236359eb56614afa))

## [0.1.3](https://github.com/KelvinChung2000/fasm-toolkit/compare/v0.1.2...v0.1.3) (2026-12-18)


### Performance Improvements

* pass old_fasm lines through the merger without conversion ([#20](https://github.com/KelvinChung2000/fasm-toolkit/issues/20)) ([a80c584](https://github.com/KelvinChung2000/fasm-toolkit/commit/a80c584f3690985df21139b62bc8050174c303d0))

## [0.1.2](https://github.com/KelvinChung2000/fasm-toolkit/compare/v0.1.1...v0.1.2) (2026-12-18)


### Bug Fixes

* make FasmValidationError a ValueError and match prefixes on whole name parts ([#18](https://github.com/KelvinChung2000/fasm-toolkit/issues/18)) ([d08bffb](https://github.com/KelvinChung2000/fasm-toolkit/commit/d08bffbf52fd742655937b8fd0651c81fd07be6b))

## [0.1.1](https://github.com/KelvinChung2000/fasm-toolkit/compare/v0.1.0...v0.1.1) (2026-12-17)


### Bug Fixes

* support Python 3.15 with the lowest declared lark ([#9](https://github.com/KelvinChung2000/fasm-toolkit/issues/9)) ([485f365](https://github.com/KelvinChung2000/fasm-toolkit/commit/485f365d67b61b1b672a92773834d5c58920a180))


### Performance Improvements

* pause garbage collection while parsing ([#13](https://github.com/KelvinChung2000/fasm-toolkit/issues/13)) ([47fe128](https://github.com/KelvinChung2000/fasm-toolkit/commit/47fe128052e7ffc9a9bbfa00380ff8c49e2d5691))


### Documentation

* add project logo ([#14](https://github.com/KelvinChung2000/fasm-toolkit/issues/14)) ([0fa905a](https://github.com/KelvinChung2000/fasm-toolkit/commit/0fa905a591cf5ac4d0d65621b7f412231512c168))
* install from PyPI in the README ([#8](https://github.com/KelvinChung2000/fasm-toolkit/issues/8)) ([749e3f7](https://github.com/KelvinChung2000/fasm-toolkit/commit/749e3f7ed161f503fffeb5e7f6a19dd7efbaaa14))

## 0.1.0 (2026-12-16)


### ⚠ BREAKING CHANGES

* compat, ir, transform, SetFeature and FeatureValue are gone. Lines use set_feature, and features use feature, start, end, value and value_format.

### Features

* add Nix packaging and distribution CI ([#2](https://github.com/KelvinChung2000/fasm-toolkit/issues/2)) ([611b678](https://github.com/KelvinChung2000/fasm-toolkit/commit/611b6782ea1275060dc644a0e4d8705485f356bf))
* improvement ([86074d2](https://github.com/KelvinChung2000/fasm-toolkit/commit/86074d227314777ff95343cab443e34506764d11))
* one typed FASM API that also replaces openXC7's fasm package ([#1](https://github.com/KelvinChung2000/fasm-toolkit/issues/1)) ([8aa37be](https://github.com/KelvinChung2000/fasm-toolkit/commit/8aa37be9889b04301d9ccdc5072b4b37dbb21bd0))
