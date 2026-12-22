# Storage and safety boundary

Programs have copied scalars and uniquely named local integer arrays. Each function invocation has its own parameters, result and local bindings. Values cannot reference a local after its lifetime. There are no user pointers, null values, heap objects, foreign calls or concurrent tasks. C automatic storage or optimized registers hold the values. The runtime borrows the host argument vector for the process lifetime and validates indices before indexing. A tracing collector is unnecessary here.

| Evidence level | Scope |
|---|---|
| Static checks | Name resolution, type consistency, binding scope, assignment permissions, conservative returns, call signatures, I/O exclusion in contracts and tests |
| Runtime checks | Signed array bounds, arithmetic, arguments, assertions, pre/postconditions, output errors and a maximum of 512 simultaneous Pinkybit calls including main or a test |
| Tested | Native boundaries, sequencing, short-circuiting, recursion, deterministic GCD checks and sampled benchmark oracles |
| Unverified | Compiler correctness, physical stack availability, host compiler and runtime behavior, termination, future resource ownership and concurrency |

No language property has a mechanized proof. Checking a contract at runtime covers only reached calls. Benchmark successes are observations.

A wide recursive function exhausted the stack during review despite the call limit. The checker now caps each function at 512 units, counting parameters, local bindings, array cells and expression nodes, including contracts. The parser bounds combined syntax nesting at 64. The regression test rejects a 4,000-local case. Units estimate complexity, not frame bytes. Stack exhaustion, resource exhaustion or external process termination can still bypass structured traps. These tools provide no sandbox for untrusted programs.

Arrays are fully initialized before use. Values stored in them are integers. No reference can be taken to an array or element. The emitted C uses fixed automatic storage and a checked index before every user subscript. The inspection field `array_cells` sums declared extents across the body even in disjoint branches. Measure copy costs and lifetime requirements before adding inferred borrowing, escape-based regions or reference counting. Mutable aliasing, recursion, escaping values and cycles require explicit rules and negative tests before any safety claim.
