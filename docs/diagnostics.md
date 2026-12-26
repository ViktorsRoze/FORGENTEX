# Forgentex Diagnostics

Diagnostics are designed for both human review and agent repair. The JSON shape
emitted by `fgx check <file> --json` is:

```json
{
  "diagnostics": [
    {
      "error": "return_type_mismatch",
      "node": "@function.name",
      "message": "return expression does not match function return type",
      "expected": "i32",
      "found": "bool",
      "suggested_patches": ["replace_return_type", "insert_explicit_cast"]
    }
  ]
}
```

`expected` and `found` are present when a useful type comparison exists.
`suggested_patches` contains stable repair intents that a semantic patch engine
or agent can map to concrete `.fgp` operations.

## As lines

Without `--json`, `fgx check` prints one line per diagnostic, and so does every
command that refuses to run or build a program with diagnostics (`run`,
`debug`, `notebook run` and `render`, `patch`, and the C, Zig, and IR
backends):

```text
if_not_bool @function.label: if condition must be bool (found str)
return_type_mismatch @function.label: return expression does not match function return type (expected str, found i64)
local_type_required @function.count: let binding 'n' requires an explicit type: an untyped literal or an empty list does not say which (found $int)
```

A line is `code node: message`, then the expected and found types wherever
they say something the message does not: a type already named in the message,
or `unknown`, is left out. The repair intents stay in the JSON. Measured with
`o200k_base` over fourteen typical mistakes, the lines cost 284 tokens where the
JSON cost 885. Output an agent reads stays in its context for every later turn,
so the difference is paid again on each one. `fgx check <file> --json` gives
every field, for anything that parses the report.

## Stable Type Codes

| Code | Meaning | Common patch kinds |
| --- | --- | --- |
| `type_mismatch` | `let` annotation and expression disagree. | `insert_explicit_cast`, `replace_local_type` |
| `local_type_required` | A `let` omits its type, in a file that does not declare `@elide(let_types)` or where its initializer (an untyped literal, an empty list) does not say the type. | `add_local_type_annotation` |
| `return_type_mismatch` | Return expression or bare return disagrees with function return type. | `replace_return_type`, `insert_explicit_cast`, `replace_return_expression` |
| `require_not_bool` | `require` condition is not `bool`. | `replace_require_condition` |
| `if_not_bool` | The condition of an `if` statement or an `if` expression is not `bool`. | `replace_if_condition` |
| `for_start_type` | A range loop's start does not have its counter's type, `usize` unless the loop names one (`for i: i64 in`). | `insert_explicit_cast`, `replace_for_start` |
| `for_end_type` | A range loop's end does not have its counter's type, `usize` unless the loop names one (`for i: i64 in`). | `insert_explicit_cast`, `replace_for_end` |
| `for_each_not_iterable` | A `for x in items:` loop walks something that is not a `Vec[T]`, `[T; N]`, `&[T]`, or `Map[K, V]`. | `replace_for_each_iterable` |
| `for_each_map_one_name` | A map is walked with one name; `for key, value in map:` names both, and `for key in map.keys():` walks the keys. | `name_the_key_and_the_value` |
| `assignment_type_mismatch` | Assignment value does not match target type. | `insert_explicit_cast`, `change_target_type` |
| `immutable_write` | Indexed write targets an immutable slice or non-mutable target. | `change_parameter_to_mutable_slice` |
| `unknown_symbol` | Local, parameter, or assignment target is unknown. | `add_local_or_parameter` |
| `invalid_lvalue` | Assignment target is not writable. | `replace_assignment_target` |
| `index_not_integer` | Index expression is not assignable to `usize`. | `insert_explicit_cast`, `replace_index_expression` |
| `index_type` | Indexed base is not an array, slice, or pointer. | `replace_index_base` |
| `not_bool` | Logical not input is not `bool`. | `replace_unary_expression` |
| `negation_type_mismatch` | Numeric negation input is not numeric. | `replace_unary_expression` |
| `comparison_type_mismatch` | Comparison operands are incompatible. | `insert_explicit_cast` |
| `logical_type_mismatch` | `&&` or `||` operand is not `bool`. | `replace_logical_operand` |
| `arithmetic_type_mismatch` | Arithmetic operands are not numeric or require an explicit cast. | `replace_arithmetic_operand`, `insert_explicit_cast` |
| `constructor_arity` | Struct constructor argument count is wrong. | `fix_constructor_arguments` |
| `struct_type_arguments` | A generic struct is written without the types it takes, `Pair` for `Pair[i64, str]`, or with another number of them. | `fix_type_arguments` |
| `tuple_binding_arity` | A binding names more or fewer parts than the tuple has, `let (a, b): (i64, i64, i64) = p`. | `fix_tuple_binding` |
| `constructor_type_mismatch` | Struct constructor argument does not match the field type. | `insert_explicit_cast`, `replace_constructor_argument` |
| `unknown_function` | Called function is not declared. | `add_function_declaration` |
| `call_arity` | Function call argument count is wrong. | `fix_call_arguments` |
| `argument_type_mismatch` | Function call argument does not match parameter type. | `insert_explicit_cast`, `replace_call_argument` |
| `invalid_cast` | Cast source and destination are incompatible. | `replace_cast_target` |
| `unknown_struct` | Field access uses an unknown struct type. | `add_struct_declaration` |
| `unknown_field` | Field access names a missing struct field. | `add_struct_field` |
| `field_access_type` | Field access base has no fields. | `replace_field_access` |
| `integer_literal_out_of_range` | Integer literal does not fit the destination type. | `replace_literal`, `change_destination_type` |
| `unsafe_required` | Assembly appears outside an `unsafe fn`. | `mark_function_unsafe` |
| `use_after_move` | Owned value is used after being moved. | `reorder_use_before_move`, `pass_by_reference` |
| `mutable_borrow_alias` | A call or indexed write aliases a mutable borrow with another live borrow of the same root value. | `split_slice_or_copy_input`, `avoid_aliasing_mutable_argument`, `reassign_borrow_alias_before_write` |
| `escaping_reference` | Returned reference is not proven to outlive the function. | `return_owned_value`, `add_lifetime_parameter_later` |
| `raw_pointer_requires_unsafe` | Raw pointer argument or return appears in safe code. | `mark_function_unsafe`, `replace_pointer_with_slice` |
| `raw_pointer_dereference_requires_unsafe` | Raw pointer indexing/dereference appears in safe code. | `mark_function_unsafe`, `replace_pointer_with_slice` |
| `secret_leak` | Safe code passed `SecretKey[...]` to logging, serialization, copying, or output APIs. | `use_approved_crypto_api`, `mark_function_unsafe_for_secret_export` |
| `unknown_effect` | Declared effect is not part of the v1 vocabulary. | `replace_effect_name` |
| `undeclared_effect` | Function body infers an effect that is not declared at the function boundary. | `add_effect_declaration` |
| `unsafe_effect_requires_unsafe` | `memory.raw` or `cpu.asm` appears on a safe function boundary. | `mark_function_unsafe`, `replace_raw_memory_effect` |
| `unknown_target` | `--target` names a triple outside the v0 target catalog. | `run_fgx_targets` |
| `unknown_target_feature` | A `cpu.<feature>` effect is not a known target feature. | `choose_known_target_feature`, `run_fgx_targets` |
| `unknown_target_family` | A `target.<family>` effect or assembly block names an unknown architecture family. | `choose_known_target_family`, `run_fgx_targets` |
| `target_arch_mismatch` | A target-specific path is incompatible with the selected target family. | `choose_matching_target`, `guard_target_specific_path` |
| `target_feature_mismatch` | A CPU feature is not available for the selected target family. | `choose_matching_target`, `replace_arch_specific_call` |
| `target_guard_required` | A feature-specific call lacks a compatible `cpu_has_<feature>()` guard. | `wrap_call_in_cpu_feature_guard`, `add_scalar_fallback` |
| `asm_unknown_dialect` | Structured assembly names a dialect outside the v1 assembly set. | `choose_known_asm_dialect` |
| `asm_target_mismatch` | Assembly dialect is incompatible with the selected `--target` triple. | `choose_matching_target`, `move_assembly_to_matching_arch_path` |
| `asm_invalid_register` | Assembly input, output, clobber, or operand register is invalid for the dialect. | `replace_register_for_target` |
| `asm_reserved_register_write` | Assembly writes or clobbers a reserved stack, program-counter, or constant register. | `use_abi_safe_register` |
| `asm_invalid_clobber` | Assembly clobber is not valid for the dialect. | `remove_invalid_clobber` |
| `asm_unknown_input` | Assembly input binding references a local or parameter that is not visible. | `bind_input_before_asm` |
| `asm_empty_op` | Assembly operation has no mnemonic. | `remove_empty_op` |
| `asm_feature_required` | Assembly instruction requires an explicit `cpu.<feature>` effect or target default feature. | `add_cpu_feature_effect`, `replace_feature_specific_instruction` |
| `asm_feature_mismatch` | Assembly instruction requires a feature not available on the selected target family. | `choose_matching_target`, `replace_feature_specific_instruction` |
| `simd_unknown_intrinsic` | A `simd_*` call is not part of the portable intrinsic set. | `replace_simd_intrinsic` |
| `simd_intrinsic_arity` | A SIMD intrinsic has the wrong number of arguments. | `fix_simd_arguments` |
| `simd_type_mismatch` | A SIMD element type, lane count, load/store source, or transform suffix does not match. | `replace_vector_argument`, `replace_vector_element_type`, `replace_load_source`, `replace_store_destination` |
| `simd_requires_vector` | A SIMD intrinsic expected a vector argument. | `replace_with_vector_argument` |
| `simd_lane_mismatch` | Mask and vector lane counts do not match. | `replace_mask_or_vector_argument` |
| `simd_requires_mutable_slice` | SIMD store destination is not a mutable slice or mutable pointer. | `change_destination_to_mutable_slice` |
| `simd_fallback_required` | Target checking found SIMD code without scalar fallback or explicit target-only marker. | `add_scalar_fallback`, `mark_target_only` |
| `simd_equivalence_test_missing` | SIMD review found no scalar/vector equivalence test marker. | `add_simd_equivalence_test` |
| `abi_repr_required` | Struct lacks `@repr(C)` for stable C ABI layout. | `add_repr_c` |
| `abi_invalid_alignment` | `@aligned(N)` does not contain a power-of-two alignment. | `replace_alignment` |
| `abi_invalid_endian` | Endian annotation is not `little`, `big`, or `native`. | `choose_little_big_or_native` |
| `abi_endian_non_integer` | Endian annotation appears on a non-integer field. | `remove_endian_annotation` |
| `abi_invalid_padding` | `padding[N]` does not contain an integer byte count. | `replace_padding_count` |
| `abi_recursive_type` | Struct embeds itself recursively by value. | `replace_recursive_field_with_pointer` |
| `abi_unknown_type` | ABI layout references an unknown named type. | `add_struct_declaration` |
| `abi_unsupported_type` | Type has no stable ABI layout in v1. | `replace_with_repr_c_struct` |

## Parse Diagnostics

Parser and patch-source diagnostics are emitted by:

```powershell
fgx diagnose <file> --json
```

Those diagnostics use the parser infrastructure schema from
[parser_infrastructure_v1.md](parser_infrastructure_v1.md), including spans,
repair hints, preserved comments, and token/source-map output.

## Complete code index

Two tiers of diagnostic code exist, and the difference matters when you are
automating repair:

- **Catalogued codes** (`PAR001`, `TYP004`, `BOR002`, …) are the frozen public
  set. Each has an entry in [the diagnostic catalog](diagnostic_catalog.md) with
  a rule, a safety classification, suggested patch kinds, and review gates;
  `fgx diagnostics list --json` and `fgx explain <code> --json` serve them, and
  `fgx fix --plan` can propose repairs for them. The 0.1 compatibility contract
  freezes their shape.
- **Rule codes** — everything below — are the strings a check emits in
  `error` / `code`. They are stable identifiers a tool can match on, but they
  carry no catalog entry, so `explain` does not know them.

Every code a check can emit is listed here, and a test walks the source to
require it: a new `Diagnostic::new("…")` that is not documented fails the suite,
so this index cannot quietly fall behind the checker.

### Parsing and lexing

| Code | Meaning |
| --- | --- |
| `invalid_token` | An unterminated string literal, or a character that cannot start a token. |

### Names, modules, and imports

| Code | Meaning |
| --- | --- |
| `duplicate_symbol` | The same name is declared in two modules of one project. |
| `duplicate_module` | Two modules in the manifest share a name. |
| `duplicate_trait` | A trait is declared more than once. |
| `unresolved_import` | An import names a module or item that does not exist. |
| `import_not_read` | An imported module's file cannot be read or parsed. |
| `imported_module_invalid` | An imported module has problems of its own; the first is named, and checking that file lists them all. |
| `import_cycle` | Modules import each other in a cycle. |
| `function_name_taken` | A function has the name of a built-in that answers every call by it, so the function could not be reached. |
| `reserved_type_name` | A declaration reuses a built-in runtime type name. |
| `reserved_trait_name` | A declaration reuses a built-in trait name (`Eq`). |
| `reserved_prelude_alias` | A function takes the name of a prelude alias. |

### Consts

| Code | Meaning |
| --- | --- |
| `const_type` | A const's type is not an integer, a float, a bool, or `str`. |
| `const_not_constant` | A const's value has a part not known before the program runs: a call, a local, a list. |
| `const_cycle` | A const's value reads the const itself, through other consts or directly. |
| `const_type_mismatch` | A const's value does not have its declared type. |
| `const_name_taken` | A const is declared twice, or has the name of a function or built-in. |
| `const_shadowed` | A parameter, `let`, loop name, or match payload takes a const's name. |
| `const_assigned` | An assignment targets a const; a `let` makes a local that can change. |

### Control flow, enums, and patterns

| Code | Meaning |
| --- | --- |
| `while_not_bool` | A `while` condition is not `bool`. |
| `match_not_enum` | A `match` scrutinee is not something a match takes apart: an enum, an `Option`, a `Result`, an integer, a string, or a bool. A float is not, since it is never compared exactly. |
| `non_exhaustive_match` | A `match` leaves cases uncovered: an enum's variants, `Some`/`None`, `Ok`/`Err`, or `true`/`false`, which the message names, or any value of an integer or a string, which only `case _:` covers. |
| `pattern_type_mismatch` | A pattern cannot match the scrutinee: a variant of another enum, `Some` against a `Result`, a string literal against an integer. |
| `unknown_enum` | A pattern or construction names an enum that does not exist. |
| `unknown_enum_variant` | An enum has no such variant. |
| `variant_arity` | A variant is not given as many values as it holds. |
| `variant_payload_type` | A variant payload has the wrong type. |
| `binding_on_data_less_variant` | A pattern binds a payload from a variant that has none. |
| `slice_range_type` | A slice range is applied to something that is not an array or slice. |
| `array_element_type_mismatch` | The elements of a list literal disagree on a type. Reported once, at the first element that disagrees. |
| `array_literal_length_mismatch` | A list literal initialising a fixed `[T; N]` has a different number of elements. |
| `argument_label_mismatch` | An argument's label is not the name of the parameter at its position; the message says where that name is, since labels do not reorder. |
| `argument_label_unsupported` | A labelled argument goes to a callee whose parameters have no names: a built-in, a function value, or an enum variant. |
| `conditional_branch_mismatch` | The two branches of an `if` expression have types that do not agree. |
| `conditional_borrow` | An `if` expression chooses between borrows, which cannot be tracked yet; an `if` statement can bind each. |
| `ambiguous_method` | A method call's name is required by two traits, or is both a function and a trait's method; the message names the qualified calls to choose between. |
| `try_operand_type` | `?` is applied to something that is not an `Option` or a `Result`. |
| `try_return_mismatch` | A `?` would return a `None` or an `Err` from a function that does not return that kind, or returns a `Result` with a different error type. |
| `try_in_closure` | A `?` appears in a closure body, where it would return from the enclosing function. |
| `copy_struct_field` | A struct marked `@copy` has a field that is not copied: a list, a map, a borrow, or a struct without the mark. |
| `return_in_cell` | A notebook cell has a `return`, but a cell has no caller to return to; `?` stops a cell instead. |
| `duplicate_cell` | Two notebook cells share a name, and so would share an id. |
| `format_value_not_displayable` | A format string hole holds a value that is not an integer, float, bool, or string. |
| `slice_range_bound_not_integer` | A slice range bound is not an integer. |

### Function values and generics

| Code | Meaning |
| --- | --- |
| `not_callable` | The callee is not a function value. |
| `changed_argument_not_a_place` | A built-in that changes its first argument in place (`sort`, `push`, `insert`, …) was given a temporary value, so the change would be lost. Bind the value with `let` first. |
| `format_spec_type` | A format spec asks for another kind of value: `x`, `b`, `o`, or `d` an integer, a precision or `e` a float, `0` a number. |
| `builtin_not_a_value` | A built-in that changes its first argument in place was used as a function value; called through a value it would change a copy. Call it in a closure. |
| `fn_value_arity` | A function value was called with the wrong number of arguments. |
| `fn_value_arg_type` | An argument to a function value has the wrong type. |
| `invalid_fn_type` | An `Fn[...]` type omits its return type before the effects marker. |
| `invalid_fn_binder` | A `forall[...]` entry is not a named type parameter with optional bounds. |
| `fn_binder_position` | `forall[...]` must be the single first argument of `Fn[...]`. |
| `fn_effect_position` | `effects[...]` must be the single final argument of `Fn[...]`. |
| `duplicate_fn_binder` | A function-value binder is repeated. |
| `duplicate_fn_binder_bound` | A binder repeats a bound. |
| `duplicate_fn_effect` | A function-value effect is repeated. |
| `unknown_fn_effect` | A function-value effect is not a known effect. |
| `unresolved_fn_binder` | A binder cannot be inferred from the call. |
| `unused_fn_binder` | A binder cannot be inferred from the signature that declares it. |
| `duplicate_type_param` | A generic type parameter is repeated. |
| `duplicate_trait_bound` | A trait bound is repeated. |
| `missing_trait_bound` | Equality on a generic type needs an `Eq` bound. |
| `unknown_bound_param` | A bound references a type parameter that does not exist. |
| `trait_bound_not_satisfied` | A concrete type does not satisfy a bound the callee requires. For a built-in the bound is a closed set (`Show`, `Ord`, `Num`), and the message says what the built-in takes. |
| `unresolved_trait_bound` | A bounded type parameter cannot be inferred for a call. |

### Lending

| Code | Meaning |
| --- | --- |
| `lent_value_given_away` | A parameter taken as `&T` or `&mut T` is returned, stored, or passed on by value. |
| `lent_parameter_shadowed` | A local takes the name of a `&mut T` parameter. |
| `lending_function_not_a_value` | A function with a `&mut T` parameter is used as a function value. |
| `reference_not_a_parameter` | `&T` is written for a field, a local, or a result, where only a parameter is lent a value; or a struct, a variant, or a tuple would hold a slice, `&[T]`, which it would outlive. Hold a `Vec[T]`, or keep the slice a parameter and hold a position in it. |
| `trait_method_lends_to_change` | A trait's method takes `&mut T`, which is not supported yet. |

### Built-ins told a type, patterns, and layouts

| Code | Meaning |
| --- | --- |
| `type_argument_needed` | `from_json` is called without the type to make, as in `from_json[User](text)`. |
| `type_not_readable` | The type has no JSON form: a function, a map whose keys are not text, or a name that is not declared. |
| `invalid_pattern` | A regular expression written in the call is wrong; the message says where. |
| `invalid_layout` | A date layout written in the call has a field that does not exist. |

### Traits, implementations, and associated items

| Code | Meaning |
| --- | --- |
| `builtin_trait_impl` | `Eq` conformance is structural and cannot be implemented explicitly. |
| `unknown_trait` | A bound or implementation names a trait that does not exist. |
| `unknown_impl_trait` | An `impl` names an unknown trait. |
| `unknown_impl_bound_param` | An implementation bound references an unknown type parameter. |
| `duplicate_impl_trait_bound` | An implementation repeats a trait bound. |
| `duplicate_impl_type_param` | An implementation repeats a type parameter. |
| `unconstrained_impl_type_param` | An implementation type parameter never appears in its target type. |
| `duplicate_trait_item` | A trait declares the same item twice. |
| `duplicate_trait_method` | A trait declares the same method twice. |
| `duplicate_trait_method_impl` | An implementation maps one method more than once. |
| `duplicate_trait_const_impl` | An implementation defines one constant more than once. |
| `duplicate_trait_type_impl` | An implementation defines one associated type more than once. |
| `missing_trait_method_impl` | An implementation is missing a required method. |
| `missing_trait_const_impl` | An implementation is missing a required constant. |
| `missing_trait_type_impl` | An implementation is missing a required associated type. |
| `trait_const_impl_missing` | A use site needs a trait constant no applicable implementation provides. |
| `associated_type_impl_missing` | A use site needs an associated type no applicable implementation provides. |
| `unknown_trait_method` | A trait has no such method. |
| `unknown_trait_method_call` | A call names a method the trait does not require. |
| `unknown_trait_method_function` | A method maps to a function that does not exist. |
| `unknown_trait_const` | A trait has no such constant. |
| `unknown_trait_const_access` | A constant access names a constant the trait does not declare. |
| `unknown_trait_type` | A trait has no such associated type. |
| `unknown_associated_type_projection` | A projection names an associated type the trait does not declare. |
| `unknown_projection_trait` | A projection names a trait that does not exist. |
| `unknown_trait_default_function` | A method default references a function that does not exist. |
| `trait_method_arity` | A trait method was called with the wrong number of arguments. |
| `trait_method_arg_type` | An argument to a trait method has the wrong type. |
| `trait_method_signature_mismatch` | A bound function does not match the method it implements. |
| `trait_method_bound_not_satisfied` | A receiver type does not implement the trait a call requires. |
| `trait_const_not_constant` | A trait constant is not a literal constant expression. |
| `trait_const_type_mismatch` | A trait constant has the wrong type. |
| `trait_default_not_pure` | A default function must be safe and pure. |
| `trait_default_signature_mismatch` | A default function does not match the method it defaults. |
| `unresolved_trait_self` | A trait method call cannot infer `Self` from its arguments. |

### Concurrency

| Code | Meaning |
| --- | --- |
| `concurrency_handle_type` | An operation needs a handle of its own constructor (`Task[T]`, `Channel[T]`, …). |
| `task_arity` | A task callable must take exactly one argument. |
| `task_not_callable` | A task needs a typed one-argument function value. |
| `task_input_type` | A task input does not match the callable's parameter. |
| `task_continuation_input_type` | A task result does not match the continuation's parameter. |
| `task_group_capacity_type` | A task-group capacity is not an integer. |
| `channel_capacity_type` | A channel capacity is not an integer. |
| `channel_value_type` | A sent value does not match the channel's element type. |
| `clock_tick_type` | A clock operation needs an integer tick count. |
| `timer_delay_type` | A timer reschedule delay is not an integer. |
| `timer_interval_period_type` | A timer interval period is not an integer. |

### Shared values and pipelines

| Code | Meaning |
| --- | --- |
| `share_default_type` | A shared value's default does not match its declared type. |
| `share_invalid_version` | A version reference is not `<share>@<canonical unsigned version>`. |
| `share_unknown_binding` | A capsule binds a shared value that is not declared. |
| `share_versioned_writer` | An explicit version reference cannot be used for an `rw` binding. |
| `shared_multiple_writers` | Two capsules claim `rw` on one shared value. |

### Capsules, sandboxes, and effects

| Code | Meaning |
| --- | --- |
| `capsule_missing_version` | A capsule does not declare a runtime version. |
| `capsule_missing_sandbox` | A capsule does not declare a sandbox policy. |
| `capsule_missing_typed_boundary` | A capsule declares neither a typed input nor a typed output. |
| `capsule_empty_code` | A capsule's body is empty. |
| `capsule_call_arity` | A capsule was called with the wrong number of arguments. |
| `capsule_arg_type` | A capsule input has the wrong type. |
| `capsule_fixture_arity` | A `mock` has a different input/output count than the boundary. |
| `capsule_fixture_type` | A `mock` value's type differs from the boundary type. |
| `capsule_unpinned_dependency` | A capsule dependency is not pinned to a version. |
| `capsule_ecosystem_mismatch` | A dependency belongs to another language's ecosystem. |
| `capsule_invalid_artifact_policy` | An artifact policy is malformed. |
| `capsule_invalid_render_policy` | A render policy is malformed. |
| `capsule_invalid_encode_policy` | An encode policy is malformed. |
| `sandbox_effect_uncovered` | A declared effect has no matching sandbox grant — the check that keeps a declaration from outrunning its policy. |
| `sandbox_invalid_limit` | A resource limit is malformed, for example `sandbox "limit.wall_ms x"`. |
| `sandbox_invalid_redaction` | An audit redaction rule is malformed. |
| `shell_capsule_no_allowlist` | A shell capsule does not declare an explicit command allowlist. |
| `shell_command_wildcard` | A shell allowlist uses a wildcard, which grants more than it names. |
| `contract_capsule_no_abi_hash` | A smart-contract capsule does not declare an ABI hash. |
| `contract_capsule_secret_key` | A smart-contract capsule requests secret-key or wallet access, which is denied. |
| `gpu_capsule_no_target` | A GPU capsule does not name an architecture (`sm_NN` / `compute_NN`) in its `env`. |

### Exactness

| Code | Meaning |
| --- | --- |
| `exact_arithmetic_uses_float` | An `@exact` function uses floating point directly. |
| `exact_arithmetic_calls_inexact` | An `@exact` function reaches floating point through a call; the message names the callee and the far end of the chain. |

### Carried sections

The project filesystem's checks. See
[the project filesystem](project_filesystem.md).

| Code | Meaning |
| --- | --- |
| `blob_payload_invalid` | An inline payload is not valid base64. |
| `blob_size_mismatch` | A payload does not decode to the declared byte count. |
| `blob_hash_mismatch` | A payload does not match its declared `sha256`. |
| `blob_inline_too_large` | More than 256 KB is carried inline; it belongs in the store. |
| `blob_store_unverifiable` | A store-backed blob declares no hash, so its bytes cannot be verified. |
| `note_target_missing` | A note is on a node that does not exist. |
| `note_reply_missing` | A note replies to a note that does not exist. |
| `note_reply_cycle` | A note replies to itself. |
| `note_author_unqualified` | An author is neither `agent:<name>` nor `human:<name>`. |
| `note_status_unknown` | A status is neither `open` nor `resolved`. |
| `section_duplicate_name` | Two carried sections share a node id. |
| `section_timestamp_invalid` | A timestamp is not fixed-width UTC (`YYYY-MM-DDTHH:MM:SSZ`), which the change feed compares as text. |

Reading a payload from code (`section_text` / `section_bytes`):

| Code | Meaning |
| --- | --- |
| `section_ref_unknown` | The id names no section carried in this file. |
| `section_ref_not_a_payload` | The id names a node with no payload, such as a note. |
| `section_ref_not_literal` | The id is not a string literal. A computed id could name a section that is not there, which the checker can rule out entirely only if the id is written down. |
| `section_payload_out_of_line` | The blob keeps its bytes in the store, which a run cannot read yet. Carry it inline, or extract it and read the file through a granted effect. |
| `section_payload_not_utf8` | `section_text` was used on a payload that is not valid UTF-8; `section_bytes` reads it. |
