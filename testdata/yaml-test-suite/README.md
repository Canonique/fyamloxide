# YAML Test Suite

Test data of <https://github.com/yaml/yaml-test-suite>, used by
`crates/fyamloxide/tests/yaml_test_suite.rs`. It is not part of the published
packages.

- Release: `data-2022-01-17`, commit `6e6c296ae9c9d2d5c4134b4b64d01b29ac19ff6f` of
  the `data` branch.
- Source: <https://github.com/yaml/yaml-test-suite/archive/6e6c296ae9c9d2d5c4134b4b64d01b29ac19ff6f.tar.gz>,
  SHA-256 `cc4a08f9ccc1cb2e66f32b3f1192bf1f07b3175682bbb715bf709bafa70322d4`.
- License: MIT, in [`License`](License), taken from commit
  `da267a5c4782e7361e82889e76c0dc7df0e1e870` of the `main` branch.
- Left out: the `name/` and `tags/` directories of links, and the files
  `emit.yaml` and `lex.token`, which no test reads. The rest is unchanged.
