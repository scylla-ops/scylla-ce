# scylla-proto

The wire types of [Scylla](https://github.com/scylla-ops/scylla-ce) CI/CD. This crate holds the Rust code of the protos of Scylla, made with `prost` and `tonic`, and the descriptors of each proto file (`FILE_DESCRIPTOR_SET`). It also gives the version text of a build of the server or of the runner (`version`).

The protos are in the repository [`scylla-protos`](https://github.com/scylla-ops/scylla-protos). The package holds the generated code and a copy of the protos, so a build needs no `protoc` and no git submodule. A build script of a dependent crate finds the folder of the protos in `DEP_SCYLLA_PROTO_INCLUDE`.

To build a runner, use [`scylla-runner-sdk`](https://crates.io/crates/scylla-runner-sdk). Its public API has its own types, and no type of this crate.

## Stability

The API only adds. A change never gives a field number a new type or a new meaning, and never uses a number again. To replace a field, a change adds a new field and marks the old field as deprecated. The old field stays until the next breaking version. That version removes the old field, reserves its number and its name, and records the removal in the changelog.

The crate has the version of the Scylla server that it comes with.

## License

The Functional Source License 1.1, ALv2 Future License (`FSL-1.1-ALv2`). Each version becomes Apache-2.0 two years after its release. See [`LICENSE`](https://github.com/scylla-ops/scylla-ce/blob/main/LICENSE).
