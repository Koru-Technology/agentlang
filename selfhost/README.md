# Self-hosted Agentlang compiler

The Agentlang compiler written in Agentlang. It parses, resolves, type- and effect-checks and
elaborates a project exactly like the Rust implementation (byte-identical diagnostics and
elaborated source), and compiles it to a native binary by emitting Rust on the shared runtime
crate (`../runtime`, `agentlang_rt`).

## Commands

```
agentlang check DIR                 diagnostics, inferred effects and the elaborated program
agentlang build DIR OUT RUNTIME     compile DIR to a Cargo crate in OUT and build it with cargo
agentlang parse FILE | tokens FILE | resolve DIR
```

## Bootstrap

```
selfhost/bootstrap.sh     # stage1 (interpreter compiles the compiler) -> stage2 (stage1 compiles it)
selfhost/compare.sh       # selfhost vs Rust on every project; compiled programs vs `agentlang run`
```

`bootstrap.sh` fails unless stage1 and stage2 generate identical Rust (the fixpoint). The
compiler ends up at `target/selfhost/stage2/target/release/agentlang`.

## Layout (`src/agentlang/`)

| Stage | Modules |
|---|---|
| lexing, parsing | `lexer`, `parser`, `pexpr`, `pstmt`, `pitem`, `ast`, `printer` |
| project, names | `project` (files, `agentlang.toml`), `resolve`, `rbody` |
| types, globals | `types`, `stdlib` (generated from `src/stdlib.rs`), `globals`, `gbuild` |
| checking | `ctx` (generated), `cunify`, `cscope`, `cexpr`, `ccall`, `cops`, `cstmt`, `cmatch`, `citem` |
| elaboration, driver | `elab`, `driver` |
| native code | `emit` |

## Code generation

Every value is an `agentlang_rt::Value` (the interpreter's representation). Each Agentlang
function becomes a Rust function; std calls go to the same natives the interpreter uses, and
operators to `agentlang_rt::ops`, so compiled programs and `agentlang run` cannot disagree on
arithmetic, ordering, failures or messages. A typed backend (Rust structs, enums and `i64`
instead of `Value`) is the next step for speed.

`testdata/check` holds programs with errors (one diagnostic per function); `testdata/run` holds
programs whose output, runtime errors and exit codes must match the interpreter's.
