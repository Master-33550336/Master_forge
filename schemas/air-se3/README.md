# air-se/3

This is the identity format of the model language. It says which bytes a design has, so that two people who never speak write the same ones. `v1.toml` holds every tag, order, width, limit and name. This file holds the rules. If you can write two different byte strings for one design and both follow this text, the text has a mistake.

## 1 What this is

### 1.1 Files and what the schema digest covers

| File | Holds | In the schema digest |
|---|---|---|
| `v1.toml` | types, tags, limits, hashes, faults, refusals, primitives | yes |
| `README.md` | the rules | yes |
| `definitions-v1.txt` | the first registered definitions that are no primitives | no, each one binds itself by its digest |
| `examples-v1.txt` | worked examples with bytes and digests, made by a script | no |

The schema digest is BLAKE3-256 in derive-key mode with the context `w1 air-se/3 schema`. The input is the list (section 2.2) of two fields: the exact bytes of `v1.toml`, then the exact bytes of `README.md`. `examples-v1.txt` begins with the digest. One changed byte in either file is another schema and another profile. This holds for a field that nobody uses too.

Where an example and this text differ, the text is right and the example is a mistake. For one thing the examples decide: the M of each definition of version 1 is the one in the `meaning` lines of `examples-v1.txt`. Another M under such a name is a mistake of the definition file or of the reader. A new definition adds a line and changes no other one.

### 1.2 Names and state

- Profile: the text `air-se/3`. Core: the text `air-core/3`. Schema: the 32 bytes of the schema digest.
- `writes = "off"`. Until the format is switched on, records of this format exist only as private test data. A record with an unknown profile or schema may be looked at within the limits. It is never run, never reused and never a proof subject.
- air-se/2 keeps its bytes, its reader and its digests. Neither format reads the other.

### 1.3 What is not in the identity

Display names, names of lengths and rows, layout of an editor, comments, where a design came from, contracts, evidence, assumed or found value ranges, the direction in which a model writes, weights and first states of a run, storage pages, cuts, storage IDs, strict bits and shared lists. A learning rule has its own digest (section 14). None of these may change a digest of this format.

A storage ID, a view digest and a digest of this format are three kinds. One never stands in the place of another. An equal view or an equal storage ID proves nothing about equal meaning.

## 2 Bytes

Every value has exactly one spelling. A reader refuses every other one.

### 2.1 Tuple

A `tuple` is the number of its fields as u64, then for each field in the order of `v1.toml` its length in bytes as u64 and its bytes. All fields are written. No field is ever left out.

### 2.2 List

A list is written like a tuple: count, then length and bytes of each entry. The order counts. An empty list is the count 0 and nothing else. Whether a list may be empty is said where it is used. The second word in `list(type, limit)` names its largest count in `[limit]`.

### 2.3 Sum and enum

A sum is the tag as u32, then the tuple of the fields of that case. An enum is a sum whose cases have no fields: tag, then the count 0. So each enum value has 12 bytes. Tags are the numbers in `v1.toml`. An unknown tag is refused.

### 2.4 Option

An option is a sum with two cases. Absent is the tag 0 and an empty tuple. Present is the tag 1 and a tuple of one field.

### 2.5 Numbers

`u8`, `u32`, `u64` and `i64` have 1, 4, 8 and 8 bytes, little-endian, `i64` in two's complement. Counts, lengths, positions and indices are u64. There is no shorter or longer form. A Boolean is one byte, 0 or 1. A digest is its 32 bytes in order. No width of the machine, no pointer, no order of a host table and no arena number enters a value.

### 2.6 Bits of elements

The bits of one element are its exact bits, little-endian, in the size of its type: 8 bytes for f64, i64, u64, 4 for f32, i32, u32, 2 for bf16, f16, i16, u16, 1 for i8, u8, bool. A Boolean is 0 or 1. +0 and -0 differ. The bits of a NaN are kept as they are, so two NaN with other bits are two values.

### 2.7 Text

Text is valid UTF-8, byte for byte as given. Nothing is normalised. Its limit counts bytes. An empty text is refused (`Malformed`, reason `text`), except in the field `text` of `numeric_rules`.

### 2.8 Whole numbers of any size

Where a whole number has no fixed width, it is a tuple of two fields: one sign byte (0 for zero and above, 1 for below zero) and the size, little-endian, without a zero byte at the end. Zero has the sign 0 and an empty size. No type of version 1 uses this form. It stands here for extensions and for records beside this format.

### 2.9 Sets and tables

A set is written like a list. Its entries stand in the order of their bytes, compared byte by byte as unsigned numbers, a shorter one first if it is the beginning of the longer one. The bytes compared are those of the entry without its length. A table is ordered in the same way by its key. An entry or a key that stands there twice is refused.

### 2.10 Defaults and absence

A value that a definition gives by default is written out at each use. An absent option is written only where absence has a meaning of its own: an optional setting that is not given, a missing floor, unit, name, range, upper limit, instance, body promise or formal definition. An instance 0 is not an absent instance.

### 2.11 Notation of the examples

`name(a, b)` is a tuple or a case with its fields in order. `name` alone is a case without fields. `[a, b]` is a list or a set. `none` and `some(a)` are options. Digests and bytes are hexadecimal after `0x`. Text stands in double quotes, or as `0x` and its bytes if it holds a double quote.

For types the examples and `definitions-v1.txt` also use a short form. `E[N, 3]` is a tensor with element E and two axes with the role `none`. `N@time` and `N@batch` give another role. `E floor f32 unit "m"[N]` adds a floor and a unit. `E[*]` is `shaped`. `key` is the type of section 4.9. `token strict` and `token "log"` are tokens. A capital letter in brackets is a length. One capital letter as an element is an element variable. All ports of the short form have the role `value` and no name.

A length in brackets or in a setting may also be written out as a case of `dim`: `add(N, -1)`, `scale(2, N)`, `quotient(N, 2)`. `state T` is a State of T, and `tuple(T, U)` a tuple inside it.

A line `row (parameters) rows` of the examples is a region. Its parameters have the role `input` in place of `value`. Its yields are the results of its last row, in order, and nothing else. All rows before the last one are submitted too. A region with more than that prints its header: the parameters, then the word `yields` and the yields. Text after `where` gives ranges as in `N in 1..8`, constraints as in `within(add(N, 1), 1..8)` or `conditioned(D, 6, [equal(N, 2)])`, and with the word `entry` before it an entry predicate.

## 3 Digests

### 3.1 The function

H_tag(tuple) is BLAKE3-256 in derive-key mode. The context is `w1 air-se/3 ` with its last space, then the tag: `meaning`, `parameter`, `node` or `region`. The input is the bytes of the tuple. Its first field is always the schema digest.

### 3.2 M, the meaning of an operation

M = H_meaning(`meaning`). The 16 fields after the schema digest are, in order: dialect, name, version, signature, defaults, type rule, information flow, effects and control, NaN observation, numerics, commuting operands, numeric and fault rules, meaning (`semantics`), body promise, formal definition, dependencies. Section 6 explains them. Derivatives, lowerings, costs, evidence and other implementations are not in M.

### 3.3 P, a parameter

P = H_parameter(schema, position, port). The position counts from 0 in the region that has the parameter. Two parameters at one position with one port have one P, also in two regions. The region that uses P gives it its scope.

### 3.4 D, a node

D = H_node(schema, M, results, attributes, children, inputs).

- `results`: the port of each result, in port order, the strict token last (section 9.3).
- `attributes`: section 8.1. `children`: the region digests in the order of the signature.
- `inputs`: one reference for each operand, in port order, the strict token last.

Two calls with one D may be two evaluations. The region lists its yields, and the stored record lists the rows. Equal D means equal value and faults, not one run.

### 3.5 R, a region

R = H_region(schema, parameters, scope, states, starts, resets, interface, yields). Section 10.

### 3.6 References

A reference is (tag, digest, port). The tag is `parameter` or `node`. For a parameter the port is 0. For a node it is the number of the result. `meaning` and `region` are refused here with `Dangling`, reason `digest`.

## 4 Types

### 4.1 Element types

`dtype` lists 15 element types. `f8e4m3` and `f8e5m2` can be described. No operation of version 1 takes them.

### 4.2 Floor

A floor is the least float format in which a value may be held. It stands beside a concrete float element and is itself a float format, else `FloorMismatch`. The element type need not cover the floor. A lowering must.

A float value with the role `state`, `decay` or `rule_state` must have a floor. The usual one is f32. It is written out, never left to the reader. A missing one is `FloorMismatch`.

Which format covers which: f8e4m3 and f8e5m2 are covered by f16, bf16, f32, f64. f16 and bf16 by f32 and f64. f32 by f64. Each covers itself. A lowering keeps the asked format if it covers the floor, else it takes the floor if that covers the asked format, else f32.

### 4.3 Units

A unit is a text label of a tensor and part of its type. Two units are equal if their bytes are equal. There is no calculation with units. The signature of an operation says for each element variable whether a unit is allowed (section 6.3). If it is, all operands and results of one unit class have the same unit, or none has one.

`add`, `sub`, `neg`, `reduce_sum`, `reduce_max`, the two values of `where`, `convert`, `cast@1` and all copies and moves of elements (`index`, `stack`, `stop_gradient`, `roll`, `broadcast`, `reshape`, `transpose`) have one unit in and out, or none. The result of `const` may have any unit or none. `lt` and `ge` compare two values of one unit, or two without. `nonzero` takes any unit, because it only asks whether the number is 0. The results of these three never have a unit, also as a float. `mul`, `div`, `square`, `sqrt`, `exp`, `matmul`, `mod`, `quot`, `cast@2` and the weight formats take no unit. A condition of `where`, `cond` and `while` and the index of `switch` have no unit. States, carries, operands and yields of a child keep the unit of their type. A forbidden unit in a signature or on a condition or switch index is `UnitMismatch`. At the test yield of a `while`, check the condition for a unit before comparing its type. Other differences found when comparing whole types in step 10 of section 13.1 stay `ShapeMismatch`, including differences of unit.

The body of a definition is checked for units like every other region, once without a unit and once for each unit class of the definition with a unit in all variables of this class. A row that refuses one of them refuses the definition (`DefinitionInvalid`, reason `binders`).

### 4.4 Lengths of axes

A length is written with the seven cases of `dim`. `length(k)` is length number k of the scope. `literal` is a number. In `scale` the number stands first. The divisor of `quotient` and `remainder` is at least 1, else `ShapeMismatch`, reason `shape`. `quotient` rounds down, and `0 <= remainder < divisor`.

An expression is kept as the design has it. Nothing is folded, sorted or simplified: `add(N, M)` and `add(M, N)` are two lengths of which one is another spelling in the design, and they have two digests. There is one exception. An expression that holds no `length` is refused with `NotCanonical`, reason `spelling`. It must be a `literal`.

A length is **bounded** if it has a range whose upper limit holds only bounded lengths. The lower limit does not count. A limit that leads back to its own length bounds nothing. Such a range is the one in its declaration, in a signature the one of its `fresh` source, or a `within` of this length alone in `constraints` of the same scope. An `equal` of this length alone with k, in `constraints` or in `entry`, counts as the range `k..k`. So `equal(H, K)` bounds H if K is bounded, and K if H is bounded. One such range is enough. A `within` in `entry` and every premise do not count.

A `product` is an **open product** if both its sides hold a length and one length in it is not bounded. It may stand in two places. One is a whole side of a `conditioned` constraint (section 5.2), also in `entry` or in a premise. The place decides: the same product inside a longer expression of that constraint is refused. The other is a port or a setting, if `constraints` of the same scope has a `conditioned` constraint, not one in a premise, of which the same product is a whole side. In a port or a setting it may be a part of a longer expression. The products inside an open product are part of it. "The same" is decided by section 5.7: their normal forms are equal. So `product(W, H)` may stand beside `D = product(H, W)`, and the two spellings keep two digests. A side with a divisor below 1 or with a product that does not fit (section 5.8) allows nothing. In a signature its own `constraints` count. In every other place it is `ShapeMismatch`, reason `shape`.

The length of an axis is at least 0. A literal below 0 is `ShapeMismatch`. An expression with a length and a negative number is an open check of its row, with the fault `ShapeMismatch` (section 9.1). All this holds for a length in a setting too.

### 4.5 Axes and roles

An axis is a length and a role: `none`, `time` or `batch`. The tag 0 is not used and is refused. The role belongs to the place where the axis stands. Two axes with one length may have two roles. A role is part of the type and changes the digest.

A formal axis with the role `none` in the signature of a definition takes any role. Another formal role takes only itself.

### 4.6 Types

| Case | Is | Where it may stand |
|---|---|---|
| `tensor` | elements in row-major order, last axis fastest | everywhere |
| `key` | a key of a random generator | everywhere |
| `token` | the place in a chain of effects | ports |
| `state` | a State that holds a value of a type: a tensor, a key, or a tuple of such types | ports |
| `tuple` | an ordered product | only inside `state` and in ports of an opaque operation |
| `term`, `set`, `distribution` | described only | ports of an opaque operation |
| `opaque` | a named foreign type with the digest of its own schema | ports of an opaque operation |
| `shaped` | a tensor of any rank with one element variable or type | only in the signature of a definition |

A type in another place is refused with `Unsupported`, reason `operation`. A tensor, a key or a tuple never holds a token or a State.

### 4.7 Ports and roles

A port is a type, a role and an optional name. A name is only for a value that the outside sees under this name. It counts. It stands only at the parameters and yields of a program root. A name inside is refused with `PortMismatch`, reason `role`. A label is no name and is not written.

| Role | Where |
|---|---|
| `value` | everywhere |
| `input`, `parameter(slot, instance)` | parameters of a program root |
| `buffer`, `decay`, `rule_state` | everywhere |
| `state(law, delay)` | on a type `state`, at parameters, yields and results of `state_out` |
| `output`, `objective`, `metric` | yields of a program root |

`parameter(slot, instance)` is a weight. One weight used twice is one parameter used twice. Two slots or two instances are two weights, also with equal values. In a signature every role is `value`, and `value` takes every role of an operand.

The law of a State is `recurrent`, a value that each step replaces, or `append(axis)`, a value with room on this axis for all steps. A step adds places along this axis and preserves the places already written. The delay gives the number of steps until a value is read. Its minimum is 1 (`minimum_delay`). A delay 0 or an axis that the value does not have is `StateMisused`.

### 4.8 Rank zero

A single number is a tensor with the shape `[]`. It has one element. There is no other form. Only a tensor with an axis of length 0 is empty.

### 4.9 Keys

A Key is `key("threefry2x32", 1)`: two u32 words. Another scheme or version is refused with `Unsupported`, reason `operation`. A Key is never a tensor, never an element and never the value of an element variable.

A Key is used at most once on each path. An operand and a yield are uses. The branches of `cond` and `switch` are separate paths, so a Key that goes into the row counts once. A Key may be a carry of `scan` or `while`. It may not be a sliced operand, a sequence or a constant of `map`, `scan` or `while`. The test of a `while` never gets it. A second use is `KeyReused`, also if a result is never read. A Key that nobody uses is allowed.

A State holding a Key, also inside a tuple, counts like a Key. Each operand and yield counts as one use, except the first operand of `state_out`, which gives up the old value. Reading it and yielding it unchanged is `KeyReused`. It may be a carry. A State without a Key has no such use limit.

Only `rng_split` and `fold_in` make keys from keys. Two different keys are two different uses. Nothing here says that their bits are independent.

### 4.10 State

A value of type `state` goes from a parameter through `core.ctrl/state_out@1` to a yield. It may also be an operand and a result of `call`, `cond` and `switch`, and a carry of `scan` and `while`, with the same type each time. It is never a sliced operand, a sequence or a constant of `map`, `scan` or `while`, because a State flows only through `state_out`, a child or a carry. A State among the constants is `StateMisused`. A State among the sliced operands or sequences is no tensor, so `AxisMissing` answers at the row (section 13.1). `state_out` takes the State and its new value and gives the State after the step.

The parts of a State are its tensors and its Keys, depth first and from left to right, also those of a tuple inside a tuple. `state_out` takes one operand for each part in this order. A tuple is no operand.

The only way to read a State as a value is `core.ctrl/state_read@1`. A State where a tensor or Key is asked is still `StateMisused`. The read leaves the State unchanged. It gives one result per part in the order above, each with role `value` and the part's type, including its floor, unit and axis roles. A parameter gives what the run brought for this step, a child parameter what its operand holds, a carry its value this round and a result of `state_out` the new value just written.

The law and delay act only between steps. For delay d, step t reads the whole value yielded at step t − d, or the start if t < d. Steps begin at 0. A reset other than `never` replaces all d values. A State holding a Key must have delay 1 and reset `never`, since an earlier Key must never come back. Another delay is `StateMisused` at `states` and another reset is `StateMisused` at `resets` in section 13.1.

## 5 Lengths

### 5.1 Numbers of lengths

The name of a length is a label. Its number is its place in the scope. Lengths are numbered from 0 by first use. For a region walk in this order:

1. the parameters in order,
2. the rows in canonical order (section 10.1), of each row its result ports, then its settings, then nothing else,
3. the ranges of the declarations, in the order of the numbers given so far. A length that is new there gets the next number and its own range is walked later,
4. all lengths that steps 1 to 3 did not reach, as one set. They stand in the entry predicates, in `constraints`, or only in the range of such a length.

Inside a port walk the axes from left to right, inside an expression the left side first. For step 4 the order of a set is not known before the numbers are. So these lengths are numbered together by this rule: try every order of the whole set, also an order that puts a length of `constraints` before one of the entry predicates, write the scope and the interface with their sets sorted, and take the order with the least bytes (`scope`, then `interface`). At most six such lengths are allowed in a region, that is 720 orders. A seventh is refused with `LimitExceeded`, reason `tied lengths`, before any order is tried.

For the signature of a definition walk the operand ports, the result ports, then the settings (a `length` setting names its length), then the ranges in fresh sources. A length that stands only in constraints is numbered by the same least-bytes rule.

A reader never renumbers. Another order is `NotCanonical`, reason `numbering`.

### 5.2 Scope of a region

The scope holds one declaration for each length and one set of constraints.

- `open(range)` is a length that comes from outside. Its range is optional and is then a promise of the caller. It is checked when the region is entered, like an entry predicate. Below, **declared range** means only this range of an `open` length.
- `fresh(range)` is a length that a row makes from data. Its range is needed. The row checks it (section 5.5).
- A range is `low` and an optional `high`, both included. It must hold at least one whole number: `low` is at most `high`. So `-5..-1` may stand for an expression. `3..2` is refused with `ShapeMismatch`, reason `empty range`, also when only a use makes it so.
- No length is below 0. So a literal limit below 0 is `ShapeMismatch`, reason `shape`, in a declaration, in a fresh source of a signature, in a `within` of a single length, and as the k of an `equal` of a single length. An `open` range may have two sides with the same bytes only if they are a number, as in `2..2`. For a length or an expression k write `equal` with k in `entry` instead of `k..k`.

Constraints:

| Case | Says |
|---|---|
| `equal(a, b)` | a = b. The side with the smaller bytes stands first |
| `divisible(a, n)` | n divides a. n below 1 is `ShapeMismatch`, reason `shape` |
| `within(a, range)` | a lies in the range. If the two sides of the range are the same k, byte for byte, a number or any length, it is written `equal(a, k)` and not here. `product(H, W)..product(W, H)` has two sides |
| `conditioned(a, b, premises)` | a = b if all premises hold. The sides stand as in `equal`. The premises may be empty. Then it says a = b, and it stands only if one of its sides is an open product (section 4.4), which `equal` may not hold. If no side is one, write `equal` |

A statement in which a length stands is kept as it is written, also if it is always true: `equal(a, a)`, a `conditioned` with two equal sides, `divisible(a, 1)`, `within(a, 0..)`, and `open` with the range from 0 without `high`. Each has its own digest, and leaving it out gives another design. A use can still answer it with an open check, `ProductTooLarge` or `empty range`.

A constraint in which no length stands is decided at once. A true one says nothing and is refused as a second spelling of nothing. A false one is `ShapeMismatch`, reason `shape`. For `conditioned` only the premises are looked at in this way.

**Assumed and checked.** Inside its own region an entry of `constraints` is an assumption. It answers no comparison and sets no strict bit there. Whoever uses the region as a child checks it. A program root has no caller: its `constraints` stay assumed and no run checks them. A declared range and an entry predicate (section 10.4) are checked whenever the region is entered, also at a program root. So the constraint `equal(N, 2)` and the declaration `2..2` are two designs with two digests, and both may be written. A declared range and an entry predicate are checked at the same moment with the same fault. So between these two there is one spelling: `equal` of a single length and a literal, and `within` of a single length, do not stand in `entry`. They are written as the range in the declaration. This is said of the entries of `entry` themselves and not of their premises. In `constraints`, in premises and in a signature both forms may stand.

Every other spelling of a range or a constraint is `NotCanonical`, reason `spelling`.

The set of constraints is part of R. Inside the region a `conditioned` equality of `constraints` is used only to replace one side by the other, with its premises named. Constraints that are not linear, except a `product` as in section 4.4, are refused. An assumed or found range of a value is no constraint of this format.

A check of a declared range, of an entry predicate or of an entry of `constraints` has three answers. It uses no constraint of the region that enters, also if that region has the same one. Each length has the value of section 5.7. "low is at most a" is true if both are equal by section 5.7 or if both are numbers in this order. It is false if both are numbers in the other order. Else it is unknown, also if low is 0. "a is at most high" is the same. A range is true if both parts are true, and false if one is false. Else it is unknown. `equal` is the comparison of section 5.7. `divisible` is known only for a number. A `conditioned` predicate is true if one premise is false or a = b is true. It is false if all premises are true and a = b is false. Else it is unknown.

If the check is false in a run, the row that enters stops with `ShapeMismatch`, a program before its first row: first the ranges in the order of the length numbers, then `entry`, then for a child `constraints`, each in the order of the set. A range that holds no length with the numbers of the run makes its check false, also as the range of a premise. A child is checked each time it is entered. A child that is not chosen, or that has no lane or round, is not checked in the run. The answers of a record do not depend on that (sections 9.1 and 13.1).

### 5.3 The source of each length in a signature

`lengths` of a signature has one entry for each length number. The entry is a list with exactly one source. No entry is `ShapeMismatch`, reason `unbound length`. Two entries are `ShapeMismatch`, reason `multiple length sources`, also if both would give one number.

| Source | The length is |
|---|---|
| `operand(port, path)` | read from the type of this operand at this axis |
| `setting(slot)` | the value of this typed setting at this use |
| `result(port, path)` | read from the declared type of this result at this use |
| `fresh(producer)` | made from data (section 5.5) |

`path` follows the declared port type from the outside in. At a State append 0 for its only child. At a tuple append the index of the chosen child, counting from 0. At the tensor append the axis number. For N in `state i32[N]` the path is `[0, 0]`. For N in `state tuple(key, tuple(i64[], i32[3, N]))` it is `[0, 1, 1, 1]`. The formal type at that place must be `length(k)` itself, not an expression, else `unbound length`. If the type at the use has no such axis, the length has no value yet, and the comparison of this port refuses the row.

If several sources are possible, the definition says which one it has. The definitions of `definitions-v1.txt` use the first that exists of: the first operand axis in port order, a setting, the first result axis. Every other place where the length stands is a check that both are equal, not a second source. It is compared with the earlier places too (rule 8 of section 5.7).

### 5.4 Admission

- A source that needs its own length, a later result, or a value that is not there is `unbound length`.
- The body of a form 1, 2 or 3 definition is a region with its own numbers. Its length is bound at the first place where it stands alone in the body parameters, else in the body yields. For form 2 the body length is the product of the shape. For form 3 it is the axis of the view. These lengths have no entry in the signature.
- A body length that stands neither in a body parameter nor in a body yield, and is not `fresh` there, is `unbound length`. This also holds for an unused row.
- `positions` and `extent` read a length that is bound. A scalar number never gives an axis its length.
- At a `call` or in another child the same rule holds: the first place where the length stands alone in the parameters, else in the yields. `add(N, 1)` gives N no value. An unused row of the child counts too.

### 5.5 Fresh lengths

`builtin` names the registered computation, its input operands, its range, its guard, its fault and its site. The one guard is `within_range`: the number must be at least 0 and lie in the range. `site` is the place of this guard among the guards of the operation, from 0. `row(row, result, path)` is for a definition with a body: the body row that makes the length, in canonical numbers.

The number is made once for each run of the row. The guard comes before any use. If it fails, the row stops with the named fault and gives no result. Each row and each visit has its own length, also with equal numbers. Two results of one row that name one length share it. A lane of `map`, a round of `scan` or a branch may not give out a result with its own fresh length: `multiple length sources`. Through `call` each fresh length of the child is one fresh length of the call.

A possible failure of the guard sets `can_stop`. An overflow while the number is computed is its own fault at its own place.

No operation of version 1 has a fresh source.

### 5.6 The program root

A program root has no caller that declares its results. Each length must stand in a parameter or be `fresh`. Else `ShapeMismatch`, reason `unbound length`. The same region may still be a child.

### 5.7 Comparing lengths

Admission and `can_stop` use one evaluation. It knows nothing but the row. It uses no constraint, no range and no solver to answer a comparison. An answer is true, false or unknown.

1. Replace each length of a signature by the value of its source, and each local by its expression. All lengths have their value before the first port is compared.
2. Calculate closed parts exactly. Take the arm of a decided choice. Run a loop over a closed list.
3. An open part keeps its expression: the operation and its evaluated parts in order. Two open values are equal if their expressions are identical. Else the answer is unknown. A local is its expression, its number does not count. The entry of an open list is named by the number of open loops around it.
4. Only products have a normal form: one whole number and the sorted multiset of the other factors. The factor 1 with one other factor is that factor. The number 0 has no other factors.
5. Two lists of different length are unequal. One unequal pair makes them unequal. All pairs equal make them equal. Else unknown.
6. `and` with a false part is false, `or` with a true part is true, also beside an unknown part. Parts are read from the left. After a part that decides, the rest is not read.
7. A part that has no value behind an undecided condition is equal to nothing, not even to itself.
8. A length that stands alone at several places is compared at each place with its source and with every earlier place. So M, 3 and 4 for one length are refused: M answers nothing, but 3 and 4 are unequal. The same holds for a length of a child, for the one shape of an elementwise definition, for the length T of `map` and `scan`, and for the operands of `stack` and its result.

A comparison that is false refuses the record, also in an unused row, in a branch that is not taken and beside an empty tensor. An unknown one stays as a check of its row in every run: `ShapeMismatch` for lengths, `ElementCount` for `reshape`.

A solver may later answer more questions with the constraints. Its answers are implied, inconsistent, open with a check at run time, or unknown after a stopped search. They change a compiled plan. They never change a stored bit or a digest.

| Row | Answer |
|---|---|
| `f32[D] + f32[H*W]` with `conditioned(D, H*W, [])` in `constraints` | accepted, the check stays |
| `f32[T] + f32[U]` | accepted, the check stays |
| `f32[2,3]` times `f32[4,5]` | refused |

### 5.8 Products

For every shape of a port, every product in a rule and every product in a scope or an entry predicate: count each zero and each open factor as 1, multiply the absolute values. The result must fit i64. Else `ProductTooLarge`. So `f32[0, 65536, 65536, 65536, 65536]` is refused although it is empty. The same check runs again when open lengths get numbers, on import and on specialisation. Lengths that do not fit are refused with `ProductTooLarge` before the first row. This check sets no strict bit and is no fault. A length that a run makes and that does not fit stops the run by a limit (section 13.3).

## 6 Definitions

### 6.1 Signature

`operands` lists the operand rules, `results` the result rules, without the strict token. `one(port)` is one port. `group(minimum)` stands last and only in a primitive: any number of ports, at least the minimum, whose types the text of the primitive fixes. Another place of a `group` or a `repeat` is `DefinitionInvalid`, reason `form`. `repeat(port, count)` is the only result rule of its definition and gives as many equal ports as the expression says. The expression reads only settings and literals. A closed repeat count outside 1 through `results` is `PortMismatch`, reason `count`. Section 6.6.1 defines its domain at definition checking.

`children` is `exactly` or `at_least` a number of regions. A definition with a body has `exactly(0)`.

`constraints` hold for every use. They are checks of the row, in the order of the set, after the shapes.

### 6.2 Settings and defaults

A setting has one of five types.

| Type | Value at the use |
|---|---|
| `number(dtype, low, high)` | `number`, with this dtype and inside the limits that are given. A NaN is inside no limit. A limit that every number of the dtype keeps is absent, for example 0 and 255 for u8. Written out it is `NotCanonical`, reason `spelling`. A float dtype has no such limit |
| `numbers(dtype)` | `numbers`, a list of elements of this dtype |
| `axes` | `axes`, axis numbers in the order of the design. No number twice, else `AxisRepeated` |
| `length(k)` | `length`, gives length k of the signature. It is checked like the length of an axis (section 4.4) |
| `literal` | `literal`, the bits of all elements of the result in row-major order, or `common` |

`common` is `zero`, `minus_zero` or `one` in the element type of the result. `minus_zero` is 0 for whole numbers. For bool `one` is true. `common` stands exactly where the element type of the result is a variable. `literal` stands exactly where it is concrete. The other spelling is refused.

`defaults` has one entry for each setting. `required`: the use must have a value. `default(v)`: the design may leave it out, and the record then holds v. `optional`: the use holds `none` or a value. An absent value where it is not `optional` is `SettingInvalid`.

### 6.3 Element variables

Only a definition and its bodies may have an element variable. `elements` lists its domain and its unit class. The domain is a list of concrete types, not empty, in the order of their tags, none twice. Variables are numbered by first use in the operands, then in the results. A variable that stands in no operand and no result is refused. All these are `DefinitionInvalid`, reason `binders`.

A variable stands for the whole precision: element, floor and unit. So all places with one variable have the same floor. Beside a variable in a port the fields floor and unit are absent. `unit_class` absent: this variable takes no unit. Variables with one class number have one unit. Classes are numbered from 0 by first use in the order of the variables. Another number is `DefinitionInvalid`, reason `binders`.

A region that is a body or a child of a body numbers its own variables by first use in its parameters, then in its yields in order, inside a port as the type is written. It does not list domains. The combinations of types it admits are all those that every submitted row admits, also an unused one, an unselected branch and a child. A variable that no parameter and no yield names is refused (`Unsupported`, reason `element type`), because no signature could say what it is.

A reader sees only the rows that stay. So the writer computes the admitted combinations and every `can_stop` once more from these rows alone, in the children too. If the strict bit of a row (section 9.2) differs, the definition is refused with `DefinitionInvalid`, reason `binders`. If only `can_stop` differs, and the row is strict for another reason, nothing is refused, and the answer from the rows that stay counts. An unused row that changes no strict bit changes nothing in the record. Every choice of the domains of a definition must be admitted by its body, else `DefinitionInvalid`, reason `binders`.

For a body the type rule fixes which variable of the signature each of its variables is: form 1 and 2 by the ports in order, form 3 by the operand of each view and by the results.

If the variables are not used for an operation, it is registered as one definition for each concrete type.

### 6.4 The four forms

| Form | `type_rule` | `semantics` | Work |
|---|---|---|---|
| 0 primitive | `builtin(name)` | `builtin(name)`, the same name | the text in `numeric_rules` |
| 1 match | `match` | `region` | ports fit the signature, then the body runs once on the operands |
| 2 elementwise | `elementwise` | `region` | all operands and results have one shape. The body runs once on them as one axis. The result gets the shape back |
| 3 table | `table` | `region` | the rule of section 6.5 |

The name of a builtin is `dialect/name@version` of its own record. `worker(digest)` in either field is a reviewed program under its digest. `opaque` is section 6.14. `none` means that no meaning is given: such an operation can be described and not used. Another pair is `DefinitionInvalid`, reason `form`. The form is not stored in M. It follows from the two fields.

### 6.5 Tables

A table is the number of operands of the signature and a list of 1 to 256 instructions.

| Instruction | Does |
|---|---|
| `let(e)` | appends the value of e to the locals |
| `need(e, f)` | e must be true. Else the fault f |
| `gives(e)` | the shape of each result. Exactly one, before `emit` |
| `open(k)` | uses operand k, a Key, closes it and appends its two words as a new operand of type u32[2]. Section 6.13 |
| `emit(count, arguments)` | runs the body. Exactly one, last |

`need` takes `ShapeMismatch`, `AxisMissing`, `ElementCount`, `NotPermutation`, `SettingInvalid` and `EmptyAxis`. The first five are type errors: decided false refuses the record. `EmptyAxis` never refuses. It is a fault of the run, also for a literal 0.

Without a count the body runs once and gives all results. With a count n it runs for r = 0 to n-1 in this order. r is a new local after all others. Round r gives result r. The count is an expression over settings and literals.

Arguments are the operands of the body, in order. The strict token comes after them.

- `view(k, groups)` reads operand k. `groups` is a list of lists of digits, one list for each axis of the body operand. A digit is (extent, step). The axis length is the product of its extents. The element at a place is found by adding coordinate times step over all digits, with the last digit of a list running fastest. Step 0 repeats. For a view that is not empty the sum of (extent - 1) x step must be below the number of elements of the operand. Prove this once at registration. Check it also for an unregistered definition as in section 6.6.1. It sets no bit.
- `scalar(t, e)` is a new number of type i32, i64, u32 or u64. If the value does not fit, the row stops with `IntegerOverflow` before this round.

The result of the body has the elements of the declared shape in row-major order. If the body result has several axes, their lengths multiply to the same number, and the elements keep their order.

### 6.6 Expressions

The types are `int` (i64), `bool`, `digit` and lists of one type. An empty list names its item type. Slots count from 0.

| Expression | Value |
|---|---|
| `int`, `local`, `setting`, `declared`, `shape(k)` | a number, a local, a setting, the shape of result 0, the shape of operand k |
| `list(type, items)`, `range(n)` | a list, the numbers 0 to n-1 |
| `each(l, e)`, `keep(l, e)` | e for each entry, the entries for which e is true. The entry is the next local inside e and is gone after it |
| `at(l, i)`, `count(l)`, `product(l)` | entry i, the number of entries, the product (1 if empty) |
| `stride(l, i)` | the product of the entries after i. i must be a place of l |
| `find(l, v)`, `permutation(l)` | the first place of v, whether l holds each of 0 to count-1 once |
| `add`, `sub`, `mul`, `mod`, `power` | whole numbers. `mod` as in section 7.3. The exponent is at least 0 |
| `equal`, `less`, `and`, `or`, `not` | conditions. `equal` takes two values of one type, `less` two numbers |
| `choose(c, a, b)` | a if c is true, else b. Only the chosen one is evaluated |
| `bits(x, at, n)` | n bits of x starting at bit `at`, least significant bit first. Require x ≥ 0, 0 ≤ at < 64 and 0 ≤ n ≤ 64 − at. See section 6.6.1 |
| `digit(extent, step)` | a digit, both at least 0 |

A setting `number` is read as an exact `int`, or as a `bool` if its dtype is bool. `numbers` and `axes` are lists of `int`. A `length` setting is its value. A `literal`, an optional setting and a float setting cannot be read.

Parts are evaluated from the left. A list has at most 256 entries. Check a generated list or shape when it is made, in phase 4 for a definition and phase 5 for a use (section 13.4). Every number that is reached fits i64. That no reached expression fails (a place outside, a divisor below 1, a value not found, a number outside i64) is proven when the definition is registered. If one fails later, the definition is wrong: the run stops without an answer and its claims are withdrawn. It is no fault of the program. At registration prove reachability over the whole declared domain under the preceding conditions. A condition is decided if it holds for every input that reaches it or fails for every such input. Otherwise cover both outcomes, each on the inputs that take it. A part reached by no input generates no value and incurs no limit check on generated values. Keep the reached shapes to bind the body. Do not evaluate the table again with the settings replaced by unknowns. The rows of the body still have their own phase 5 checks. At phase 4 apply section 6.6.1 to reached expressions and the domain, including in unregistered definitions. It does not replace the registration requirement for all reached instructions, or the rule of section 5.7 at a use.

#### 6.6.1 Checking a definition by cases

Use one traversal for the original check, every restart and every replay. A replay uses concrete values. Follow the phase and submission orders of section 13.1. Within a step, unless a more specific order follows, enter each occurrence in field order, depth first, lists by increasing index, sets in the order applicable under section 13.1. Finish a child before its next sibling. Apply an operation after its required children. Never reorder for a cache, shortcut a known answer or use another witness to change the first refusal. An implementation must give the same answer and first place as this traversal.

At rule check syntax, types, slots and instruction order in that sequence, each over the whole rule in the order above, including skipped arms. Then check for published proof reuse. Otherwise finish arity before starting the rule through its reduction. A fixed arity uses the single comparison below. Use one case tree for the counts if present and one for the rule if there is a table or reduction. Skip absent parts. After these checks verify the signature domain as specified below. The first refusal wins.

The published registration proofs here are the 27 definitions from core.tensor/add@1 through core.weights/codebook_scaled@1 in definitions-v1.txt, in file order, pinned by section 1.1. Freeze this list for this schema. Take the first entry whose signature, defaults, type rule, numerics and semantics have the same field bytes, comparing those fields in that order. Reuse its proof for these checks only. This includes an exact registered M. The proof assumes section 5.8 at each reached product. Reuse never discharges that admission check. Primitives without count, table or reduction expressions skip the expression checks. Later additions use the case procedure. Still check all other fields, dependencies, claims, body, uses and rights. A name or local registry entry selects no proof. Only an approved M gives rights.

For counts take all canonical settings after filling defaults, including every allowed override, with their declared types, ranges, list limits and distinct axes. Read length settings as nonnegative values of their source. A count may bind its own loop entries. Its only external inputs are settings. It must close at a use under section 13.1, row step 5. No port, later need, signature constraint or caller can remove a setting before this check.

For the signature and defaults of the published Key split, matched by those two fields alone, use the realizable child counts 1 through the lesser of `split` and `results` for the definition proof. This applies also if the table differs. Check the actual count expressions on that domain. At a use keep the full setting check at step 3 and the arity check at step 5, including zero and values above `results`. No other count narrows its own input domain.

At rule checking in phase 4 use the signature result ports and the declared ports of the referenced body's `yields`, resolved in phase 3. On each side count only ports whose type is not `token`. Neither `token(named(...))` nor `token(strict)` contributes a data result. A Key and a State each contribute one. Where a body exists, with neither repeat nor counted emit compare the fixed signature data count to the body data yield count once, before any cases, even when the domain is empty. A mismatch gives `PortMismatch`, reason `count`.

This comparison leaves both full port lists intact. Keep every required channel port and check every port in order against the full signature. Named channels retain their names, positions and single-use checks. Check the strict token's presence, last position and chain independently under sections 9.2–9.4 and 13.1. Equal data counts discharge none of these checks. The body's own region checks stay in phase 5.

In each count case bind only the settings in slot order. Evaluate repeat, if present, and check its result, then do the same for a present emit count. Require each in 1 through `results` before the next step. Apply the same data count to the signature after multiplicity, counting a repeated data port once per copy without expanding it. For counted emit first compare the signature data count to the emit count, then the body data yield count to one. Otherwise compare the body data yield count to the signature data count. Apply yield tests only where there is a body. For a count outside the interval or a disagreement give `PortMismatch`, reason `count`.

For each rule case take all choices of the signature. Bind type choices first, then settings in slot order. Recompute repeat then emit when present, requiring each multiplicity fixed before advancing, without repeating the agreement checks. Bind each length once in length-number order. Read the source value directly, without checking the containing port early. Check its range there, including a fresh guard, by the range procedure below. Use that value for each occurrence. Check operands then declared results in port order, copies in increasing order. Check constructor, rank, then axes by index. Compare a repeated length first to its source, then to each earlier place in encounter order under section 5.7. Then check signature constraints. Include each permitted rank and shape of every shaped port. Do not use a later check, a promise, a body outcome or a particular caller to exclude an input.

Finish each constraint before the next, in the three steps of section 13.1 at a child. Walk all constraint, range and dimension nodes in each of the first two passes, even in nested premises after a false one or beside identical sides. First compute and retain the dimensions, checking products as their factors become available. Second check each range for emptiness by comparing low ≤ high when high exists. A failed fit or empty range excludes that assignment. Suspend at the first mixed fit or emptiness test. Third visit only reached constraints and truth comparisons, using the retained dimensions. Prior signature refusals and checks at a use keep their own places.

For membership in a range test low ≤ a first. If false, the answer is false. Otherwise test a ≤ high if high exists, including when the lower test is unknown. An absent upper test contributes true. Combine under section 5.2 before acting on uncertainty. If membership remains unknown, record the **first unknown bound comparison in that order**, with just its two operands. When both are unknown, the lower comparison alone supplies the split coordinates. This order also applies inside premises.

For conditioned equality visit premises in order, recursively. Continue past unknown premises. The first false premise makes the implication true and ends this comparison. Otherwise compare the two sides. Equal sides make the implication true. Unequal sides with all premises true make it false. In all remaining cases carry the first unknown comparison from the premises, then the sides if no premise was unknown. Discard pending comparisons of a predicate once decided. A divisible test on a varying value is unknown and carries that value. Suspend on an unknown truth only after the whole entry remains unknown, using its carried comparison. A false entry ends that path.

Follow sections 6.5 and 6.6 in instruction order. Finish a let before binding it. Check each need immediately. Evaluate gives once and compare to results in order. A failed need or gives comparison ends that path. A signature input that fails product admission is outside the domain. A later product check applies only where reached. It cannot erase an earlier error. Check each generated list or shape at creation, at every level, before using it. An excess gives `LimitExceeded`, reason `count or length`. Keep reached shapes with their conditions for body binding. No path removes a static type obligation.

For counted emit check rounds 0 through count−1 in order, with the round local. For uncounted emit check once without that local. Use the already computed count. An open Key contributes a new source of shape [2] at its instruction. Finish each argument, including its view bound or scalar conversion, before entering the next. Check the invocation after all arguments. Do not run a body to decide a definition. For match check one invocation. For elementwise compare each shape to each later one in port order, then flatten in that order before checking one invocation.

Continue to a separate reduction once after the last invocation check, on precisely the assignments still reaching that point. Preserve all prior conditions, including retained gives comparisons. Restore only the original shapes and settings. Drop table, loop and round locals and any opened operands. A stopped path generates no reduction values. A split or replay in the reduction restarts the rule on that case with the same inputs, including every preceding guard. Without a table, carry forward the conditions of the corresponding rule in the same way.

For a view evaluate groups first. Require a fixed group count. For each group in order require a fixed length and compute the product of extents. Check the resulting shape product, then the source shape product, requiring a fixed rank for each and using axis order. An empty product is 1. Inspect every digit for emptiness in group and entry order. Any definitely zero extent means no read. Otherwise suspend on uncertain emptiness before subtracting. For a nonempty span start at zero and add (extent − 1) times step for every digit in the same order. Compare once to the source count. Only an upper sum below the lower source count proves safety. Otherwise suspend for replay. Concrete equality or greater gives `DefinitionInvalid`, reason `rule`. Compute in mathematical integers. Saturation at that count is equivalent for the concrete comparison if every visit is kept. This does not change expression arithmetic or product admission.

A case is a box of inputs subject to the preceding checks. Order independent coordinates by type choices in signature order, settings, signature lengths, operands and results. Within each group follow the binding order above, nested fields in field order, length or rank before entries, entries by index. A source and all copies share one coordinate at the first place. On entering each input bind every coordinate even if unused. Represent entries up to the current maximum length or rank, on replay only up to the chosen length. For counts omit everything except settings.

Start with the declared intervals. Use dtype limits for absent bounds, false before true, 0 through the list limit for a variable length or rank, and 0 through the greatest i64 for each actual axis or signature length. Keep the full unsigned range until a checked read. Use consecutive positions in tag order for discrete choices, absent before present. For unreadable payloads use the least legal bytes for each permitted presence and type. Skip the contents. Only a verified member can refute a case.

Start the part afresh. Keep intervals for scalar values, list structure where known and references to bound values without expanding them. Assume raw shaped port product admission in a partial run and verify it at each port on replay. Check a setting's axes for distinctness at binding if the length and entries are fixed. Otherwise retain the condition until replay. Scan in order with a set, stopping at the first duplicate. Check all source ranges. An illegal input cannot witness a refusal. Computed products still require admission in the partial run.

Use only the following partial tests. At fixed values use exact arithmetic with the same visits. A range wholly inside a required numeric limit fits, one wholly outside on either side fails, and any overlap across the boundary suspends. A required fixed value must be a singleton. Suspend at the first unsatisfied demand for a fixed value or a decision. Do not strengthen a test by simplification or by solving a retained condition.

1. Compare a pair on entry. The same available reference compares equal, as do equal scalar singletons. A reference names one input or one evaluation occurrence. Reads and copies preserve it. Separate computations have separate references even when a cache shares storage. Disjoint scalar intervals are unequal. Other scalar equalities are unknown. For x < y use true if max x < min y and false if min x ≥ max y. For x ≤ y use true on identical references or max x ≤ min y and false if min x > max y. Otherwise return unknown.
2. For distinct list references compare lengths first. If either length varies return unknown. Unequal fixed lengths decide false. For equal lengths compare entries recursively in order. Compare digits by extent then step. Stop at the first unequal pair. Continue past unknown pairs. With no unequal pair return unknown if any pair was unknown, else equal. This is one comparison of the whole operands for splitting. At gives retain each unknown result comparison as a guard and continue, checking it on replay. Other required comparisons, including arity agreement and need, must be decided. Apply the range and premise combination rules above before demanding a constraint decision.
3. For add and subtract take the least and greatest endpoint results. For multiplication take the least and greatest of the four endpoint products. Check every reached integer result at its operation. For product require a fixed list length. Fold products from 1 in index order. For each factor first check the running absolute bound, then accumulate the value in the same visit. Use the minimum and maximum of max(1, abs(x)) over the factor interval for that bound, even beside zero. Stop on a failed or mixed fit. Use the same rules on dimension products and shape counts. For view offsets use the endpoint arithmetic without an i64 limit.
4. Read expression children from the left. For `choose`, `and` and `or` first require a decided test or left part. Enter only the selected arm or required right part. For `not` invert true and false and preserve unknown. Section 5.7 still governs symbolic evaluation at a use. For a digit evaluate extent then step, then check their signs in that order. For other primitive arithmetic including quotient, remainder, power and bits, after evaluating the children require fixed arguments in field order, then check validity and compute.
5. For a constructor finish each item before appending it. For range check the bound for validity and list limit before requiring a fixed length and producing entries from zero. Count reads the length interval. For each and keep finish the source, require fixed length, then visit each entry in order. Bind its local, evaluate the body or decide the filter, remove the local, then append the result or kept entry before advancing. Check each append against the list limit before it takes effect. An empty source has no iterations.
6. For at and stride evaluate the list then the index, require fixed length then fixed index, check bounds, then select or fold the suffix. For find evaluate the list then the value, require fixed length and compare entries from index zero. Return the first equal index, suspend at the first unknown comparison and fail if the scan finds no match. For permutation require fixed length and scan in order, requiring each item fixed as encountered. Return false at the first out-of-range or repeated item, testing range before insertion in the set. Otherwise return true.

A false prior condition closes that continuation. Retaining an input condition or gives guard proves safety on a superset until replay. Aside from those explicit deferrals, suspend on the first mixed prior condition, possible undefined operation or possible phase 4 error. A complete partial run closes the case.

On suspension save the unresolved check and replay the part from its start once. For each free rank take 1, each free axis or signature length 2 and every other coordinate its least value. A setting supplying a signature length uses the length choice. Clamp to the current interval. Check input legality and all preceding conditions concretely. Follow the actual path to its first refusal or end, without suspending again. Only a reached phase 4 error on an admitted input refutes. If the candidate does not refute and all coordinates are fixed, close this point. Otherwise return to the saved check.

If replay does not refute, choose the split by the following coordinate sets. They determine order only. Recompute them on each restart.

- A literal has the empty set. An independent scalar has its own coordinate. For a derived dimension use the union of its source coordinates. A whole input list or shape carries its length or rank if variable and all its possible entries up to the current upper length or rank. A fixed length has no independent coordinate. Except for the item rules below a constructed value carries the union of its evaluated operands, even if its result has become constant. Include the test and only the taken arm of a choice. Never include a skipped expression.
- A slot read, let, retained argument, bound shape or local copy preserves the set of its value. A digit or list carries the union for all its components. A range carries its bound's set. Keep the set of each individual item as well as the set of the list. A constructor stores each child’s set. A generated range stores the empty set on each literal index. An `each` item stores its body result with its own set. A `keep` item preserves the retained item’s set. When a list passes through a binding or a chosen arm its items keep their own sets recursively.
- For `each` and `keep` the local carries only the current item. After a valid `at` the value carries only the picked item. Neither adds siblings, list length, source set, filter, index expression nor the test that chose a list. For an input list the item has its own entry coordinate. For a nested list it has that sublist's set. Pick again by the same rule. This is also how find compares an item and permutation inspects an item. A demand to fix a length or index before picking still uses the length or index rule below. A whole each or keep result carries the source set and all evaluated body or filter sets. A round local carries the count's set. Count, stride, find, permutation and product as whole results carry their evaluated operands.
- Use the saved check alone. A suspended child supplies its own check, without the parent, other siblings or earlier guards. Apply the first matching rule below.
  1. For a control decision take the test value. For an undecided find comparison take the picked item and sought value. For an unresolved constraint take just the comparison or divisibility test carried by that entry. For a view's emptiness or offset test take the whole source shape and groups.
  2. For a comparison take both whole operands. For a forced list length take the whole list. For a permutation item, a setting item conversion or a gives axis sign take only that item. For any other fixed value demand take just that value, including a required multiplicity.
  3. For a product fit take the whole list being folded and any stride index, or the factors of the dimension product. For a group extent product take the group. For a fit or validity check of one value take that value. For any other failure take the evaluated operands of the failing operation.

A retained condition keeps its own set separately. Only a whole list includes its own length coordinate before its entries. No algebraic cancellation changes a set.

Split the least varying coordinate in that set. If none varies, split the first remaining varying coordinate of the case, including those of retained conditions. For [a,b] use [a,m] then [m+1,b], m = floor((a+b)/2). Restart the part on each child, finishing the lower subtree before entering the upper one. Close a parent only when both children close. Stop at the first refutation. Never change order to prefer a different error or witness.

A reached undefined expression in either count, the rule or a reduction refuses the definition at phase 4, at the failing operation on concrete replay. Use the name and reason of the matching section 13.2 entry. A skipped operation has no error. On each reached integer setting read test exact i64 conversion, including all members of a `numbers` list in entry order. For a list whose dtype fits i64 the type discharges the check with no scan. Otherwise require a fixed length before scanning. Report the first failing member. Check a range end for negativity before its length limit, and an index for membership before selection or stride. A search fails only after its last unequal item.

Check add and subtract for an i64 result. For mod require a positive divisor. For power require a nonnegative exponent before checking that the mathematical result fits i64. The zeroth power is 1.

For `bits(x, at, n)` evaluate field, start and count in order. A failing child wins before any slice check. Check for a negative field, negative start and negative count in that order. Then apply the following phase 4 checks in order, stopping at the first failure. Bit zero is the least significant bit. A valid count of zero gives zero.

| Condition | Phase | Name | Reason |
|---|---|---|---|
| at ≥ 64, even when n is zero | 4 | `BitStartOutside` | `bits start` |
| n > 64 − at | 4 | `BitCountOutside` | `bits count` |

For digit require a nonnegative extent then a nonnegative step. For a gives shape taken directly from an input shape the axes are nonnegative by admission. Otherwise require a fixed rank, then check axes for negativity in order before comparing it. Require a nonnegative reduction length when it returns.

Product admission remains separate under section 5.8. Apply it before taking a product value, including both factors of mul in order, a list product, a stride suffix and each represented shape or group product. A skipped product has no check. In the case proof a mixed fit suspends at that product. A definite failure ends that continuation without a value. On replay that assignment cannot witness an undefined expression or any later error through the failed product. Continue checking the other cases. The signature checks in phase 4 keep their own `ProductTooLarge` refusal. A rule product failure supplies no such definition refusal.

At a use check each reached product, including in a count at step 5 or in rule work at step 11. The first failed admission gives `ProductTooLarge`, reason `i64`, even beside zero. Keep the checks at import and specialisation. Product admission sets no bit and gives no run fault. Keep a generated list excess, arity disagreement and view bound violation at their own refusals. An invalid permutation returns false. A failed need, a mismatch with a declared shape or a scalar conversion fault stops that path and supplies no undefined expression error. Run faults retain section 13.3.

After the preceding proofs succeed, require at least one assignment admitted by the signature, including its settings, lengths, ports, products and constraints. Stop this check before the first rule instruction. A failed need, a stopped invocation, a skipped site, a zero extent and an empty list do not by themselves make the domain empty. Even a need that always fails with `EmptyAxis` keeps its run fault. An empty list of element choices and a range already refused during signature checking keep their earlier errors.

For a definition without a reused proof run one final case tree on just the rule prefix through signature constraints, including when it has no table. For a variable port group bind its count first at its port, from the declared minimum through the remaining port capacity. Require the count fixed before the copies. An empty count interval or input choice interval contributes no point. Apply the same traversal, replay choices, charges and split order. Close a case without a replay only if a prescribed test excludes every member or a choice interval is empty. Do not use another emptiness test. In this tree replace the usual close on completion by the following rule. At suspension or at the end of a possibly admitted prefix, replay the prefix once. The first verified member ends this tree successfully. Otherwise close a point or split on the saved check, using the ordinary fallback if the prefix finished. If the entire tree closes without a member give `EmptyRuleDomain`, reason `no assignment`. A stopped proof never establishes emptiness.

Start the event count at zero once for one definition after the published proof lookup. Use the same count for the fixed arity comparison, the count, rule and domain trees, every restart and every replay. Charge each occurrence just before the event, including failed attempts. Charges add. No event is charged for a skipped occurrence.

- One per case entry, replay entry and split. One per independent coordinate first bound in that run.
- One per visit in the Visits column of section 13.4 on this traversal. Charge on entry, including result comparisons and invocations. Repeat and emit count wrappers cost zero. No charge for the body itself, extra operations or bytes.
- One per visit to a setting declaration, length source, signature port including each repeated instance, dimension, range or constraint including premises, in each pass that visits it. One per loop iteration including a counted emit round. One per immediate entry produced by a constructor, range, each or keep.
- One per inspected equality, ordering or shape comparison pair of signature or rule values, including fixed arity, each reached bound comparison in membership, range emptiness and each pair in a search. Each outer and child pair counts once. A list pair includes its length test. An absent bound costs zero. Endpoint arithmetic, internal validity, index and counter checks add no pairs.
- One per item inspected for permutation, axes distinctness, setting conversion or the sign of a gives axis. One per factor in each product or stride, including the absolute fit in that charge. One per digit inspected in each span pass. Reading encoded port tags to obtain arity counts is structural work outside this counter.

If the next event would exceed `proof_steps`, stop before it with `LimitExceeded`, reason `definition proof`, at this M. The proof is undecided. The last permitted event may complete the proof or give a refusal. Caching or parallel work must reproduce the same event prefix and answer. No search time, solver answer, available memory or optional evidence enters the count. This is the only format limit on these proof events.

A user or AI may set a local event budget per definition. If the next event would exceed a lower local budget, stop before that event and report locally “undecided within budget”, with no format verdict. Completion at the local maximum still counts. With a higher budget the format still stops at the first refusal or completion. If the official limit is exceeded keep that refusal and its place. Only for local information the same traversal may continue. Only if that proof completes successfully within the larger budget may it add “passes with a larger budget”. This note concerns this proof alone. A later error or another stop adds no pass note. No local outcome grants admission, registration or rights.

A reader may cache rebuilt proofs locally in a temporary folder. Key by the exact M bytes, the schema digest and the reader version together. Reuse only a verified entry for that subject with the same traversal inputs and order. If the entry is absent, incomplete, corrupt, stale or cannot be verified, rebuild. The effective events, budget stops, result, first error and place must match a fresh run, including at a smaller local budget. A cache cannot bypass an earlier check or transfer a local pass to the format. Neither proof, cache, budget nor note enters the exchange or identity.

### 6.7 How many results

The number of data results is known from the settings before the rule runs. Check both counts before the table, including when a later need fails. A counted emit gives one data result per round. An uncounted emit gives all data results in one call. Count data separately from channels. In the full port list keep named channels at their signature positions and add the strict token last when required.

### 6.8 Effects and control

- `channels`: the named channels that the operation writes to, in the order of their token operands. The strict channel is never listed.
- `total`: section 6.10. `deterministic`: equal operands give equal results.
- `replay`: `pure` (may run again), `idempotent` (a second run with the same identity changes nothing), `none`.
- `control`: which control rule of section 7.2 the operation has, else `none`.

An operation that says nothing about an effect has none. What is seen and not declared is a mistake of the definition. `flow` says how information moves along the time axis: `tokenwise`, `causal_mix`, `scan_state`, `global`, `stochastic`, `opaque`, or `derived` from its body or children. A design claims nothing by it. A checker compares it.

### 6.9 Numbers, NaN, order of operands

- The working float format is f64, for every float element type. An operand is widened exactly. The result is rounded once to nearest, ties to even, to f64 and stays f64. Only `cast` rounds to the format of its target. A plan that calculates in f32 is a lowering and is compared under its own rule.
- `numerics`: `reduction(e)` holds the expression for the number of terms at the use. It is evaluated like an expression of a table. 0 is a real count of 0 terms.
- `nan`: `respects` if replacing a NaN operand by another NaN changes no result except the bits of a NaN. Else `observes`. If nothing is said it is `observes`. A definition that says `respects` and whose body observes is refused as `DefinitionInvalid`, reason `claim`.
- `commutes`: pairs of operand numbers, the smaller first, sorted, that may be exchanged without changing anything but the bits of a NaN. Another order or a number without an operand is `DefinitionInvalid`, reason `claim`. Only the view uses it.
- `numeric_rules`: the normative text of a primitive and its possible faults in the order in which they are checked. For forms 1 to 3 the text is empty and the list is empty, because the body says it. The faults are part of M.

### 6.10 The claim about the whole call

`total` true says that every admitted call ends with a result. For form 0 it is the entry of `v1.toml`. For forms 1 to 3 it is computed, and another value is refused (`DefinitionInvalid`, reason `claim`). It is true exactly if all of this holds: form 1, no setting, no child, no channel, deterministic, every axis in operands and results is a `length` and all of them are different, no constraint, no fresh source, `body_total` present and all its entries true. Else it is false.

### 6.11 The promise about the body

`body_total` is absent (no promise) or a list of Booleans, one for each choice of element types, with at least one true. The first variable of the signature changes slowest. Each variable runs through its domain in tag order. A definition without a variable has one entry. True says: after the rule has passed, every call of the body with these types ends with a result, for all lengths, values and rounds. A primitive has no promise. A wrong length or a list without a true entry is `DefinitionInvalid`, reason `claim`.

### 6.12 Body, formal definition, dependencies

`semantics = region(digest)` is the R of the body. `formal` is the digest of a formal definition, if there is one. Code enters only by the plain BLAKE3-256 digest of its exact bytes.

`dependencies` lists every digest that a field before it names, once, at first use, with its kind: `meaning`, `region` or `code`. The digests inside a named record are not listed. A definition never reaches itself.

One (dialect, name, version) has one M in a profile. A changed record needs a new version. The registry is not part of any digest: a new operation changes no old design.

### 6.13 Rights

A valid record is no permission. Before any row is dropped, the reader asks the registry of the profile whether exactly this M is approved for each of these rights that a used definition needs, itself or through a definition it uses:

- a `body_total`, with evidence for each true entry,
- the use of `open`, `key_open` or `key_close`.

Without the right the whole definition is refused with `NotApproved`. A promise is never read as false instead. A name, a version or a wrapper gives no right. A definition that only calls an approved one needs no Key right. A program that uses one of the three itself is refused in phase 7. An operation is known by its approved M, never by its name.

### 6.14 Opaque operations

An opaque operation has `type_rule = worker(d)` and `semantics = opaque(abi, implementation)`, all three plain BLAKE3-256 digests of the exact bytes. Its ports have full types. Without a declared contract its channels are `[named("foreign")]`, `total` false, `deterministic` false, `replay` none, `nan` observes, numerics `opaque`. Its row always has the strict token unless `total` is true, and it may have an `instance`. Version 1 registers none.

### 6.15 From `definitions-v1.txt` to a record

A block `definition` becomes this record. Fields not named here have the same value for all: channels empty, deterministic true, replay `pure`, control `none`, nan `respects`, `numeric_rules` empty text and empty list, formal absent, children `exactly(0)`.

| Line | Field |
|---|---|
| `definition dialect/name@version` | dialect, name, version |
| `element V: domain: class` | one entry of `elements`, in this order. The class `none` is an absent `unit_class`, a number is the class |
| `operand T`, `result T` | `one(port)`, role `value`, no name |
| `results T: e` | `repeat(port, e)` |
| `setting name: type low high: presence` | one setting and its default. The name is a label. The two limits may be missing. `none` or a missing one is an absent limit |
| `constraint c` | one entry of `constraints`, written like the text after `where` in section 2.11, with the lengths of the ports. Without such a line the set is empty. No block of `definitions-v1.txt` has one, the examples do |
| `rule` and the lines after it | `type_rule`. `let e`, `need e else fault`, `gives e`, `open k`, `emit count [arguments]` |
| `flow`, `numerics`, `commutes` | the fields of this name |
| `promise all` or `promise floats` | `body_total` with true for all choices, or for those choices with only float types. Without the line it is absent |
| `body name` | `semantics = region(R of this region)`, and the one dependency |

`total` follows from section 6.10, `lengths` from section 5.3.

A block `region name(parameters) -> yields` becomes a region. A line is `results = operation[settings]{children}(operands)`. An operation without a dialect is the primitive of this name, version 1 or the one after `@`. `def:name` is the definition of this name. Settings stand in slot order. `-` is an empty list and `absent` an absent setting.

- A `number` is written in decimal, `true` or `false`, or as `0x` and its exact bytes. A decimal float is rounded to the nearest value of its type, ties to even.
- `numbers` and `axes` are written with spaces between the entries.
- A `literal` is an element type and the elements, as in `i64 1 2`. `common zero` is a `common`.
- A `length` is a number or a capital letter.

 The strict token is not written in the text. Section 9 adds it, in the order of the lines. Yields have the role `value`. All scopes have open lengths without ranges and no constraints.

A `primitive` of `v1.toml` becomes a record in the same way: `text` and `faults` are `numeric_rules`, `type_rule` and `semantics` are `builtin` with its full name, `body_total` and `formal` are absent, no dependencies, no channels, deterministic, replay `pure`. In its `operands` and `results`, `one` and `group` are the rules of section 6.1. Its `elements` and `settings` have the form of the lines `element` and `setting`. `flow`, `total`, `nan`, `numerics`, `commutes`, `control` and `children` are the fields of these names. An entry of `commutes` is the two numbers of a pair. The fields `stops` and the inventory names do not enter.

## 7 Primitives

### 7.1 How to read a primitive

The text in `v1.toml` is the rule. Shapes named there are checked as in section 5.7. An element type outside the domain is `Unsupported`. A primitive with `group` operands or results takes any types there that its text allows. An operation that is not listed is refused with `Unsupported`, reason `operation`. Each primitive needs at most the memory of its operands and results and works through each element once, `exp` and `sqrt` with a bounded number of steps.

### 7.2 Control

| Operation | Operands in order | Children | Results in order |
|---|---|---|---|
| `call` | arguments | one | results of the child |
| `scan` | carries, sequences, constants | one: carries, one element of each sequence, constants. It gives the next carries, then one element of each stacked output | last carries, stacked outputs |
| `map` | sliced operands, constants | one: one slice of each sliced operand, constants | each result stacked |
| `cond` | one bool[], arguments | two: first for true, second for false | results of the chosen child |
| `switch` | the index, arguments | one or more, in order | results of the chosen child |
| `while` | carries, constants | two. The test takes, in order, those carries and constants that are no Key, State or token, and gives one bool[]. The body takes all of them and gives the next carries | carries |

After these the strict token is the last operand and the last result, if section 9.2 asks for it.

- The settings `carries`, `sequences` and `sliced` are the group sizes. The rest of the operands are the constants. If the sizes and the ports do not fit, it is `PortMismatch`, reason `count`.
- A `scan` has at least one sequence. A loop over a plain count T reads `positions(T)`. A scan without carries is allowed. A `map` has at least one sliced operand (entry `map_without_slices` of `[[refused]]`). Use `positions(N)` to map over a count N. A zero count of sliced operands or sequences is `SettingInvalid`, even when a result gives the length. A sliced operand of length 0 is allowed.
- One `axis` holds for all sequences or sliced operands and is the place of the new axis in every stacked output. The slice and the element of an output have this axis removed. Another layout is an explicit `transpose`. An axis that an operand or an output does not have is `AxisMissing`.
- The first sequence gives the length T. Every other one, and every stacked output, is checked equal. An open pair is a check of the row, before the first round.
- The types of a carry, a State or a token are the same before and after. A stacked output is a tensor.
- With T = 0 no round runs. The carries go through, the outputs are empty, and the child is still checked and still counts for section 9.1.
- Lanes are ordered. The fault of the first lane that has one is the fault of the row. The order of rounds is the direction. An output stands at the place of its input in both directions.
- The condition of `cond` and of the test is bool. A float is refused. The index of `switch` is one number of i64, i32, u64 or u32, compared exactly with 0 and the number of children. Outside is the fault `SwitchIndexOutside`, before any child, also if the result is not used. If the index is a literal of a `const` row with such a value, the record is refused with that name.
- `cond` and `switch` run one child. All their children have equal parameter and yield types.
- A `while` stops after the body has run `maximum` times and the test is still true, before the body runs again: `LoopBoundExceeded`. The test never sees a Key, a State or a channel. It may stop.
- A Key, a token and a State may go into all children of `cond` and `switch`.

### 7.3 Scalars

The operands and results have the shape `[]`. Whole numbers are exact. `add`, `sub`, `mul` give `IntegerOverflow` if the exact result does not fit the type. Wrapping exists only as `wrapping_add`, never as a mode. `mod` and `quot` round down: for b above 0, a = q x b + r with 0 <= r < b. -7 by 3 gives q = -3 and r = 2.

### 7.4 Casts

`cast@1` is exact, except between floats. `cast@2` rounds a float to a u64. `cast@1` still refuses 1.5 with `NotExact`. The largest f64 below 2^64 is 2^64 - 2048, so `cast@2` never rounds up to 2^64. -0.5 rounds to 0 and is accepted. -0.6 rounds to -1 and is `NotExact`. A quantizer that must not stop on a large value chooses the arm before the cast.

### 7.5 Keys

`rng_split` into n children, 1 to 2^32: child i is the block function on (key, i), and it does not depend on n. More results than the limit `results` are refused before anything is allocated. Zero children have no record. `fold_in` is the block function on (key, d). The body in `definitions-v1.txt` is the block function, Threefry2x32 with 20 rounds.

### 7.6 Conditions and reductions

- `where` takes the first value if the condition is not zero. A float condition is allowed. +0 and -0 are zero. **A NaN is not zero, so a NaN condition takes the first value.** The condition has the shape of the values or the shape `[]`.
- `where` on Keys, tokens, States or opaque values is refused.
- `lt` and `ge` take no Boolean. With a NaN the answer is false. The result is bool, or 1 and 0 in a float type.
- `reduce_max` takes floats only. A NaN gives a NaN. +0 is larger than -0. An empty reduced axis is `EmptyAxis`.
- `reduce_sum` starts with its start value and adds in row-major order of the reduced axes. An empty one gives the start.

### 7.7 What is refused

`rng_bits`, `bernoulli`, `sample`, `bitcast`, `emit` and `fault` of the inventory have no rule here. They are `Unsupported`. `[[refused]]` lists uses that this version refuses.

## 8 Nodes

### 8.1 Attributes

`settings` has one entry for each setting of the signature, in slot order. A `number` holds its dtype and its exact bits, also for a value that looks like a default.

### 8.2 Instance

`instance` tells equal calls of one block apart. It is allowed only on a row with a child and on an opaque operation, else `SettingInvalid`. Absent and 0 are two values. It counts for D.

### 8.3 Children

A child is a closed region. Everything from outside comes through its operands. The parameters fit the operands and the yields fit the results: the same element, floor, unit, rank and constructors, with element variables bound as in section 5.4. Axis roles, port roles and names need not be equal. The digest of each child stands at its place, also if two are equal.

### 8.4 Order of operands

Operands keep the order of the design. `add(a, b)` and `add(b, a)` are two nodes. Only the view may exchange them.

## 9 Order

### 9.1 Which rows can stop

Every writer and every reader computes `can_stop` for each submitted row, before unused rows are dropped. It reads only the definitions, the types of operands and results, and the settings. It never reads a stored bit, a contract, a found range or a proof. It reads the declared ranges, the entry predicates and the `constraints` of a child only as the checks of step 1. The answer is not a field of any record here. It decides where the strict token goes.

1. Do all checks of section 13.1 for the row. If one of them is open (sections 5.7 and 6.5), `can_stop` is 1. Such checks are the shapes of the ports, `constraints` of the definition, each `need`, the shape of `gives`, the range of each `scalar`, the guard of a fresh length, each declared range, each entry predicate and each entry of `constraints` of a child (section 5.2), and the sign of a length in a result port or a setting of the row (section 4.4). An operand has its type from the row or the parameter that made it and was looked at there. `EmptyAxis` counts as open unless it is proven true.
2. A `scalar` is an open check if its value is open. In a repeated `emit` each round is looked at.
3. If the definition has a `body_total` that is true for the element types of this row, and the right to it, the answer is 0.
4. Else look at the operation with the element types of this row. For a primitive use `stops` of `v1.toml`: `0` is no, `1` is yes, `integers` is yes for a whole-number element, `cast` is no for two equal types, for a bool operand and for float to float, else yes. `children` is yes if one row of a child can stop with these types, also in a lane or round that may not exist. That a child takes the strict token (section 9.2) is no reason here. It is a reason of its own for the strict bit.
5. For a definition with a body the answer is yes if one row of the body can stop, with the element types of this row in place of the variables. Lengths of the body stay open. The same holds for children of these rows. It is also yes if the body itself has a declared range, an entry predicate or an entry of `constraints`, because it is checked in every run and refuses no use.
6. In a region with element variables, the answer of a row is yes if it is yes for one of the combinations that the region admits (section 6.3).

A later proof may drop a check from a compiled plan. It changes no record.

### 9.2 Which rows carry the strict token

A row is strict if `can_stop` is 1, if it writes to a channel, if it is not deterministic, or if one of its explicit children takes the strict token.

A region takes and gives the strict token if one of its submitted rows is strict, or if its place asks for it:

- all children of a `cond` take it if one of them needs it,
- all children of a `switch` and of a `while` take it.

A child of `call`, `map` or `scan` takes it only for its own rows. No other region has it: a strict port without a reason is `OrderMismatch`, and so is a missing one. A region that takes the token only for its place hands it through.

The strict rows of a region form one chain in the order in which the design evaluates them. If a design has no such order and the order can be seen, it is refused. The writer does not invent one.

Inside a definition the token is private. A program that uses `matmul` on f32 has no token for it, although its body has one. The token of a row then begins and ends inside the call.

### 9.3 Its place

The strict token is the last parameter, the last yield, the last operand and the last result. Its port is `port(token(strict), value, none)`. A signature does not list it. The first strict row takes the parameter. Each next one takes the last result of the one before. The last yield is the last of them, or the parameter if the region has no strict row.

### 9.4 Named channels

A named channel is an ordinary port with a token type. Its place is fixed by the signature. A token is used exactly once. A program root yields the last token of each channel that it takes. A token goes through every region, branch and round that may use it. A lost or doubled token is `TokenMisused`. The first effect that happens before a fault stays.

## 10 Regions

### 10.1 Canonical rows

The design says which evaluations are shared. Two uses of one evaluation are one row. Two equal calls that the design keeps apart are two rows with one D.

Walk from the yields in order, the strict token last. Visit the operands of a row in port order, the strict token last. When all are done, append the row, once. Its children are regions of their own. The order of appending is the canonical order. A row that this walk does not reach is dropped after all checks. A strict row is always reached through its token.

### 10.2 Yields

A yield is a port and a reference. The type of the port equals the type of the source, else `ShapeMismatch`, reason `shape`. Role and name are those of the yield. A region has at least one yield, and `observations` has one entry for each, else `PortMismatch`, reason `count`. One source may be yielded twice, except a Key, a State holding a Key or a token.

### 10.3 State

`states` has one entry for each parameter with the role `state`, in the order of the parameters: the parameter and the yield that holds its next value. The yield has the same type and role. No yield stands there twice. `starts` and `resets` have one entry for each of them. `given`: the run brings the first value. `zeros`: all zero, only for tensors. `literal`: the bits, only for a tensor whose axes are literals. A reset of `start` restores the starting value. A reset of `zeros` or `literal` supplies a value under the same rules as a start. A reset of `never` leaves the State untouched. Another shape of these is `StateMisused`.

Each of them has one spelling. A `literal` whose bits are all 0, also one without elements, is written `zeros`. The bits of minus zero are not all 0, so it stays a `literal`. A reset to the value of the start is written `start`, never `zeros` beside `zeros` or the same `literal` twice. Another spelling is `NotCanonical`, reason `spelling`.

Only a program root has entries here. A State that passes through a child has the role `value` there.

### 10.4 Interface

`observations` has one entry for each yield: `completion` (seen when the program ends), `event` (at each event of its channel), `checkpoint` (at each stored step). The usual one is `completion`, also for the strict token. `entry` is the set of predicates that are checked when the region is entered.

### 10.5 Nesting

A region that the root runs has level 1. A region that this one runs has level 2. Level 64 passes, level 65 is `LimitExceeded`, reason `nesting`. The body of a definition does not count for the design that uses it. It is counted by itself, as if it were a root.

## 11 View

The view digest helps to find similar designs. It is no identity and proves nothing. It is computed for nodes and regions from the leaves up. Its context is `w1 air-se/3 view ` and then `node` or `region`. Its tuples are `view_node` and `view_region`: the fields of D and R with the name of the algorithm `nan-canonical/1` and of the projection `nan-as-a-fact/1` after the schema digest.

1. A node respects NaN if its M says `respects` and all rows in all its children respect it. The body of a definition is not looked at again.
2. A reference to a parameter is the ordered one. In a node that respects NaN, a reference to a node holds its view digest. In another node it holds D.
3. In a node that respects NaN, for each pair (i, j) of `commutes` in order: if the bytes of reference j are smaller than those of reference i, exchange them.
4. `children` holds the view digests. For a `scan` or a `while` that does not respect NaN it holds the ordered digests.
5. A region holds references to its nodes with their view digests.

## 12 Exchange

To hand a region to somebody else, write one `exchange`: profile, schema digest, the R of the root and a table. The table has one entry for each record that the root reaches: every P, D and R, every M, and the records of all bodies. A P is reached only by the reference of an operand or a yield. A parameter that nobody reads stands in its region with its port, and its P is not in the table. An entry is the tag, the digest and the exact input of the hash. Entries are sorted by the tag number of `record_tag`, then by the digest as unsigned bytes. No entry is missing, double or left over. Code and formal definitions are named by digest and do not stand in the table. Storage objects, evidence, names and learning records are never in it. They travel beside it under their own IDs.

## 13 Reading and refusing

### 13.1 Order of the checks

A reader gives exactly one answer. It works in phases. The first phase that finds a mistake answers.

1. **Envelope.** Size, then the outer count of fields and the bytes of the profile and schema fields, then the profile text, then the schema digest.
2. **Bytes.** The rest of the exchange from the first byte to the last, then each entry in the order of the table against the type of its tag. Fields are read in order, depth first. At one value: first the count against its limit, then the count against the bytes left (each field needs at least 8 bytes), then the count against the type, then each field. For a sum the tag comes before the fields. For a set or a table all entries are read, then `Duplicate` is looked for, then the order. `NotCanonical`, reason `spelling`, is checked after a value is read whole: a `dim`, a `constraint`, a `length`, a `setting_type`, a `start` or a `reset`, with the rule for its own case. What may not stand in `entry` is checked after the `interface` is read whole, and a reset that repeats its start after the `region` is read whole.
3. **Table.** Order and doubles of the table were checked in phase 2. Then for each entry in order: its digest. Then for each entry in order and each digest in it in field order: that it is there with the right tag. Then cycles. Then surplus.
4. **Definitions.** Each M, in the order of the table: `form`, `binders` (the variables, then the unit classes, then the numbers of the lengths), `defaults`, each operand and each result as at one port below, the lengths (`unbound length`, `multiple length sources`, then their ranges as at a declaration below), the constraints as at a scope below, `rule`, `dependencies`, the numbers in the claims. At `rule` apply section 6.6.1, starting with the whole rule's structural checks, before dependencies, claims and the region checks of the body. Compare the body's data yield count separately from channel ports even for fixed results without a counted emit. Keep the full port and channel checks. The body's own region checks remain in phase 5. Apply the same procedure when writing. The check of its body is phase 5 for that region, then the admitted types and the claims.
5. **Regions.** Check the three expansion counters of section 13.4 here at step 11 of each row. A dangling digest in phase 3 and an invalid definition in phase 4 therefore answer before any expansion excess. Within phase 5 the first error in region and row order wins, including a dangling port or another excess. From the leaves up: a region after the regions of its children and of the bodies its rows use, else in the order of the table. In one region: the parameters in order, the scope, `states`, `starts`, `resets`, `interface`, then each row in canonical order, then the yields. Then over the whole region, each step looking at the whole region before the next one begins: `StateMisused` for the state links, then a State among the constants of `map`, `scan` or `while`, Keys, tokens, `Unsupported`, reason `element type`, if no combination of element types is left (section 6.3), the nesting, the strict chain, the numbers of the lengths. For Keys and for tokens look first at the sliced operands, sequences and constants of `map`, `scan` and `while`, then at the number of uses.
6. **Rights.** Section 6.13, in the order of the table.
7. **Program.** Section 5.6, no element variable, no Key primitive, only if the root is used as a program.

At a result port of `state_read`, only the role `value` is allowed (`PortMismatch`, reason `role`). At one port: a type that may not stand there (`Unsupported`), then its role or name (`PortMismatch`), then a length number that does not exist (`Dangling`), then the floor, then a divisor below 1, then `ProductTooLarge`, then an open product where none may stand (section 4.4), then a negative length.

At the scope: each declaration in the order of the numbers, then each constraint in the order of the set. At `interface`: each entry predicate in the order of the set. A premise goes through all these steps before the constraint that holds it begins. The steps: a length number that does not exist (`Dangling`), a `fresh` length in an entry predicate or in the range of an `open` length (`ShapeMismatch`, reason `unbound length`, because it is not there yet), a divisor below 1, `ProductTooLarge`, an open product where none may stand, a literal limit below 0 (`ShapeMismatch`, reason `shape`, section 5.2), a range that holds no length (`empty range`), a false constraint without a length (`ShapeMismatch`, reason `shape`), a `conditioned` without a premise and without an open product (`NotCanonical`, reason `spelling`). As at a port, each step looks at the whole declaration or constraint before the next one begins. For a `conditioned` that is its two sides. In a `divisible` a number n below 1 is a divisor below 1.

At one row, in this order. Each step looks at the whole row before the next one begins.

1. The operation is one that may be used (`Unsupported`). Look up the exact M in the profile. An unregistered operation gives `Unsupported`, reason `operation`, here.
2. The number of settings (`PortMismatch`).
3. Each setting in slot order: its type and range (`SettingInvalid`), then for a `length` a number that does not exist (`Dangling`), a divisor below 1, `ProductTooLarge`, an open product and a negative length, as at a port. Then the instance (`SettingInvalid`).
4. `AxisRepeated`, in slot order.
5. The number of children, then of operands, then of results (`PortMismatch`). When checking results evaluate repeat first, then the emit count, each if present, for arity only. Use section 5.7 on the row. Check generated lists as they are made. An excess immediately gives `LimitExceeded`, reason `count or length`. Keep any earlier product admission refusal under section 5.8. At the end of each count expression require one closed integer in 1 through `results`. An open expression gives `PortMismatch`, reason `open count`. A result with no value under section 5.7, an out-of-range integer or a disagreement with the required arity gives `PortMismatch`, reason `count`, here in phase 5. An open count cannot be deferred to a guard or inferred from the submitted result list. Use data counts for result multiplicity and retain the check of the full result list with its required channel ports.
6. Each operand reference: it is a parameter of this region, or a node with this result port (`Dangling`, reason `port`).
7. Each result port by itself, as above.
8. Element types, operands then results (`Unsupported`).
9. Units (`UnitMismatch`), then floors (`FloorMismatch`), in the same order.
10. Shapes, operands then results: constructor, rank, then each axis (`ShapeMismatch`). A State where the rule has no State is `StateMisused`, here and in every comparison of two types. Then, for form 0, what follows after this list.
11. `constraints` of the definition in the order of the set, each in the three steps of an entry at a child (below). After the constraints and before any rule work, check the three expansion counters of section 13.4 for this use, including the count expressions once each. Check generated lists and shapes as they are made. Then apply the rule, taking the instructions of a table in order. The first `need` that is false answers with its own name. `ProductTooLarge` comes at the first expression that reaches it.
12. The lengths that the row leaves without a source, or with two.
13. For `switch`: an index from a `const` row that is outside (`SwitchIndexOutside`).

Step 10 for form 0. Two types are compared as a whole: constructor, element with floor and unit, rank, then each length. A difference is `ShapeMismatch`, reason `shape`.

| Operation | Checks in order |
|---|---|
| `call` | the child |
| `cond`, `switch` | the children in order, each with the operands after the first |
| `map`, `scan` | no sliced operand or no sequence (`SettingInvalid`, reason `type`). The group sizes against the ports (`PortMismatch`, reason `count`). For each sliced operand or sequence, then each stacked output: it is a tensor with this axis (`AxisMissing`), and its length against the first one. Each carry against its result. The child |
| `while` | at least one carry, and as many results (`PortMismatch`, reason `count`). Each carry against its result. The test, then the body. A unit on the test yield is `UnitMismatch` before its type comparison |
| `state_read` | the operand is a State (`StateMisused`). One operand and one result for each part (`PortMismatch`, reason `count`). Check each result against its part in order, including the roles of its axes (`ShapeMismatch`, reason `shape`) (section 4.10) |
| `state_out` | the first operand is a State (`StateMisused`). One more operand for each part of section 4.10, and one result (`PortMismatch`, reason `count`). Each value against its part. The State against the result |
| `index` | the operand has an axis (`AxisMissing`). The result has the other axes |
| `stack` | each operand against the first one, with the element of the result. The result has the new axis 0 with the number of operands as its length |
| `const` | all axes are literals and a `literal` has the bytes of all elements (`SettingInvalid`, reason `type`) |

At a child: the number of parameters and of yields without the strict token (`PortMismatch`, reason `count`), then each parameter against its operand, then each yield against its result. Before the first comparison each length of the child gets its value from the first place in the parameters, else in the yields, where it stands alone. Then each parameter and each yield is compared, by rule 8 of section 5.7. An element variable is bound at its first place and compared at every other one. A child is finished before its use, so its lengths have their canonical numbers here, also for a writer. Then the checks of section 5.2 with these lengths: each declared range of the child in the order of its lengths, then each entry predicate, then each entry of its `constraints`, both in the order of the set. A false one is `ShapeMismatch`, reason `shape`, also in a child that is not chosen or has no round. An unknown one is an open check of the row. Each of these is finished before the next one begins, in three steps: a product that does not fit with these lengths (`ProductTooLarge`), a range whose two limits are numbers here and that holds no length (`empty range`), the comparison. The first two look at the whole entry with its premises, so an empty range is refused also where it would only make a premise false. A length of the child that no parameter and no yield binds is unknown here and is found in step 12, also if only an unused row of the child names it.

A writer that builds a design makes the same checks on all submitted rows, before it drops an unused one. A mistake in an unused row, an unselected branch or a loop without rounds refuses the design. The answer follows the submitted design, also if its finished record would equal a clean one. What phase 2 refuses in a value, a second spelling for example, a writer looks for in the whole design with all children, before any other check: first every second spelling, then a set with one entry twice, then a count, a length or a depth over its limit. The order of two sides and of a set it makes itself. `equal(N, M)` and `equal(M, N)` are one entry twice. A writer has no table and no canonical order yet. So it takes the rows of a region in the submitted order, and before a region all children of its rows in this order. Declarations, constraints and entry predicates it takes in the order in which the design gives them.

A reader rebuilds every tuple and every digest and compares the bytes. Data that it does not know and that carries no meaning is kept as it is, or the original stays read-only. An unknown needed part blocks the use. A refusal, a stopped search or a limit proves nothing about the design.

### 13.2 The table

`[[refusal]]` in `v1.toml` holds name, reason and condition. A message names the reason and the place: for a length its number and the places of its sources.

### 13.3 Faults of a run

`[[fault]]` lists the named stops of a run. They happen in this order: a row stops before a later row begins. Inside a row: the open checks in the order of steps 10 to 12, but those of a child from section 5.2 when it is entered, then for each round of `emit` its scalars from left to right, then the body. Inside a primitive: the faults in the order of its list. A `need` that is false at run time gives its own name at its row. Effects before a fault stay. A fault happens also if nobody reads the result.

A fault is part of the meaning. A stop by a budget, a missing device, a broken checker, or a length made in the run whose product does not fit i64 is not. It is reported in another way and never as a fault or a value. The tag of a fault never changes. A new fault needs a new schema.

### 13.4 Limits

A maximum in `[limit]` is inclusive. Check counts before allocation. A reader works without recursion of the machine, so that the depth of a hostile record cannot break it. A user or a request may set lower limits. They are no part of the format, and their refusal says so.

#### Where limits are checked

Each line gives the phase, refusal and reason for the indicated check. A writer checks the submitted values in phase 2 as in section 13.1, then definitions and regions at the same steps as a reader. An exchange it produces must also fit the envelope and all field limits. The phase depends on the check being made. A generated list has no encoded count to check in phase 2.

| Limit | Where checked | Phase | Refusal | Reason |
|---|---|---:|---|---|
| `exchange_bytes` | Whole exchange, before reading fields | 1 | `LimitExceeded` | `exchange bytes` |
| `text`, `rule_text`, `literal_bytes`, `preimage_bytes` | Bytes of each encoded field, including each literal separately | 2 | `LimitExceeded` | `count or length` |
| `axes`, `ports`, `results`, `children`, `channels`, `settings`, `setting_items` | Encoded list count at each field that names the limit | 2 | `LimitExceeded` | `count or length` |
| `elements`, `domain`, `lengths`, `constraints`, `sources_per_length` | Encoded list or set count | 2 | `LimitExceeded` | `count or length` |
| `instructions`, `rule_items`, `faults`, `commuting_pairs`, `promises`, `dependencies`, `states`, `exchange_rows` | Encoded list count, including the items of a list constructor | 2 | `LimitExceeded` | `count or length` |
| `type_depth`, `length_depth`, `expression_depth` | Encoded depth of type, length or expression values | 2 | `LimitExceeded` | `count or length` |
| `rows` | Writer, submitted rows in one region before dropping any | 2 | `LimitExceeded` | `count or length` |
| `rule_items` | Each generated metadata list or shape during definition checking, including count expressions | 4 | `LimitExceeded` | `count or length` |
| `results` | Signature, emit and body data arity at rule checking, including fixed results | 4 | `PortMismatch` | `count` |
| `proof_steps` | Case proof for one M, section 6.6.1 | 4 | `LimitExceeded` | `definition proof` |
| `minimum_delay` | State delay below the minimum, at `states` | 5 | `StateMisused` | `state` |
| `split` | A split setting above its declared maximum at row step 3 | 5 | `SettingInvalid` | `type` |
| `rule_items` | Each list generated in a repeat or emit count at row step 5 | 5 | `LimitExceeded` | `count or length` |
| `results` | Repeat or emit arity at row step 5, including a split within its setting range | 5 | `PortMismatch` | `count` |
| `results` | Open repeat or emit count at row step 5 | 5 | `PortMismatch` | `open count` |
| `rule_items` | Each generated metadata list or shape at row step 11, including a view or a reduction | 5 | `LimitExceeded` | `count or length` |
| `rule_operations`, `rule_visits`, `rule_live_bytes` | One expansion at row step 11, after constraints and before rule work | 5 | `LimitExceeded` | `count or length` |
| `region_depth` | Nesting of regions, section 10.5 | 5 | `LimitExceeded` | `nesting` |
| `constraint_only_lengths` | Lengths left for numbering, before trying orders in section 5.1 | 5 | `LimitExceeded` | `tied lengths` |

The depth groups count nested values along one path. They count `type`, then in a separate group `dim` and `constraint` together, and in another group `expr` and `expr_type` together. The first value of a group has depth 1. The exchange table counts records. It has no row count for an individual region (sections 3 and 12). Stored row counts follow the storage schema, section 15, step 1 (`LimitExceeded`, reason `limit`).

A list or shape made by a rule may have 256 entries, including when the expression is evaluated to determine arity. The limit applies separately at every level. For a required u8 setting in 1 to 2, `count(range(add(int(254), setting(0))))` fits throughout. Replacing 254 by 255 still fits the encoding. The list of 257 at setting 2 refuses the definition in phase 4. A reached limit stops even behind an undecided condition. A skipped arm generates nothing. For the same setting, `or(less(int(0), add(setting(0), int(0))), equal(count(range(int(257))), int(0)))` passes registration. The left side is true at both 1 and 2. The right side never builds a list.

On a two-element operand, one digit of extent 2 and step chosen as 2 when all 64 required Boolean settings are true and 1 otherwise has a bad view. Changing the step to 1 in both arms passes this check. A conjunction read left to right closes an entire case at the first false setting. There is no limit on the number of assignments represented by one case.

#### One rule expansion

Check all three limits before expanding a rule at one use, in phase 5 at row step 11 after its constraints (section 13.1). At the first excess refuse with `LimitExceeded`, reason `count or length`. Stop without a claim. This refusal is not a fault and gives no value. Phase 2 still checks the limits on encoded values. Check before adding or multiplying counts so that overflow cannot make a count pass.

In each example below one row would exceed an expansion limit. Earlier and later refer to the order in section 13.1, including region order. A row that exceeds a limit answers with `LimitExceeded`, reason `count or length`, at that row.

| Other error | Phase that answers | First error reported |
|---|---:|---|
| A missing digest link | 3 | `Dangling`, reason `digest` |
| An invalid definition form | 4 | `DefinitionInvalid`, reason `form` |
| A dangling operand in an earlier row | 5 | `Dangling`, reason `port` |
| A dangling operand in a later row | 5 | The first row over its limit |
| A second excess in a later row | 5 | The first row over its limit |

In the same row a dangling operand at step 6 precedes the expansion check.

The counters start at zero for one use of a `match`, `elementwise` or `table` rule. Count the initial values first. Check the signature repeat and the emit count once each when present, then the rule in order through its last invocation, then a separate reduction if present. Stop at the first decided failure. Decoding, matching the signature, registration proofs, the surrounding graph, tensor data and work inside an invoked body are outside this count. A primitive or an external worker has no expansion by these rules. The counter of section 6.6.1 is separate.

Each row gives the visits for that form alone, the **extra** operations beyond one operation per visit, and the live bytes it adds. Add the costs of the reached children separately, left to right, every time, even for shared expressions. A skipped part costs nothing. Take the greatest simultaneous byte total. Implementation storage, pointers, alignment and further headers do not count.

**Values.** Write `B(x)` for the bytes of x. A scalar number, Boolean, reference to an open expression or marker for a part with no value costs 8. A constructed digit costs 16 for the pair, even when a component is open. A materialized list costs 8 for its length plus the sum of `B(item)` for **each** immediate item, recursively. This also applies to a read. A list can contain both open references and materialized lists. Size each item separately. Write `N(x)` for the number of immediate entries in a materialized list, zero for any other value, including an open list represented by a reference. Known lists count all their entries even when some entries are open.

Keep one shape list for every operand and every declared result, including repeated ports, and one value for each setting slot throughout. Use the empty shape for a Key or other port without axes. Fill defaults first. A present optional setting costs its value alone.

| Initial value | Visits | Extra operations | Live bytes | What is held |
|---|---:|---:|---|---|
| port shape | 0 | 0 | 8 + 8 per axis | rank and lengths |
| absent optional `none` | 0 | 0 | 8 | absence marker |
| setting `number` | 0 | 0 | 8 | number or Boolean |
| setting `numbers` | 0 | 0 | 8 + 8 per item | list |
| setting `axes` | 0 | 0 | 8 + 8 per item | list |
| setting `length` | 0 | 0 | 8 | length or reference |
| setting `literal` | 0 | 0 | 8 | handle only, regardless of the payload |
| setting `common` | 0 | 0 | 8 | handle only |

**Expressions.** Charge the visit and an 8-byte frame on entry. Keep the frame and the results of all direct children reached so far, including every loop body result. Charge the extra operations and the result bytes in the table when the expression returns, while the frame and those children are still live. Then replace them by the result alone. A failure that unwinds a frame keeps its visits and completed child charges but adds no result or return charges for that frame. For a symbolic choice, a failed first arm has no value. Still count the second arm. A limit stops the check immediately, even in a symbolic arm. Section 5.7 governs symbolic values. When the result is an open reference or a marker for no value, charge 8 for that result. At a use the counters and the rule both decide which parts to visit from the row alone by section 5.7, without using ranges or a solver. A test still undecided there is symbolic. For example, with an open length in slot 0, `less(setting(0), int(0))` is undecided at the row. A choice on this test charges both arms in order.

For `pairs(a,b)` count the immediate pairs of two materialized lists of equal length, zero otherwise. Count the whole outer length even on an early difference. This operation charge never descends into nested items or digit components. Equality itself still compares the values under section 5.7.

For a loop over a materialized list, evaluate the body once per entry, including zero times for an empty list. For a list with unknown length, evaluate the body once with a symbolic entry and charge zero input items. A source with no value has no body visit. Hold 8 bytes for the entry only while evaluating its body, whatever the item type. A read of that entry is a separate `local`. A symbolic loop result costs one reference. For `keep` this includes a filter with undecided membership.

| Expression | Visits | Extra operations | Result bytes | Children reached |
|---|---:|---|---|---|
| expr `int` | 1 | 0 | 8 | none |
| expr `local` | 1 | N(result) | B(result) | none |
| expr `setting` | 1 | N(result) | B(result) | none |
| expr `declared` | 1 | N(result) | B(result) | none |
| expr `shape` | 1 | N(result) | B(result) | none |
| expr `list` | 1 | N(result) | B(result) | all items in order |
| expr `range` | 1 | N(result) | B(result) | end |
| expr `each` | 1 | N(source) | B(result) | source, then body by the loop rule |
| expr `keep` | 1 | N(source) | B(result) | source, then test by the loop rule |
| expr `at` | 1 | 0 | B(result) | list, index |
| expr `count` | 1 | 0 | 8 | list |
| expr `product` | 1 | N(list) | 8 | list |
| expr `stride` | 1 | N(list) plus the number strictly after the index when both list and index are known | 8 | list, index |
| expr `find` | 1 | immediate entries through the first equal or undecided comparison inclusive, else N(list) | 8 | list, value |
| expr `permutation` | 1 | N(list) | 8 | list |
| expr `add` | 1 | 0 | 8 | left, right |
| expr `sub` | 1 | 0 | 8 | left, right |
| expr `mul` | 1 | 0 | 8 | left, right |
| expr `mod` | 1 | 0 | 8 | left, right |
| expr `power` | 1 | 0 | 8 | base, exponent |
| expr `equal` | 1 | pairs(left,right) | 8 | left, right |
| expr `less` | 1 | 0 | 8 | left, right |
| expr `and` | 1 | 0 | 8 | left, then right unless left is false |
| expr `or` | 1 | 0 | 8 | left, then right unless left is true |
| expr `not` | 1 | 0 | 8 | condition |
| expr `choose` | 1 | 0 | B(result) | test, then the chosen arm if decided, both arms in order for a symbolic test, neither for a test with no value |
| expr `bits` | 1 | 0 | 8 | field, start, count |
| expr `digit` | 1 | 0 | 16 | extent, step |

**Rule and instructions.** These rows have no expression frame of their own. Retaining an expression result does not make a further copy. A count expression has its own expression charges. A missing count costs nothing. Only a counted emit has a round index.

| Form | Visits | Extra operations | Live bytes | Order and lifetime |
|---|---:|---|---|---|
| signature `repeat` | 0 | 0 | 0 | check and release the count result |
| emit count | 0 | 0 | 0 | check and keep the count result to table end |
| rule `match` | 1 | 0 | 0 | invoke once |
| rule `elementwise` | 1 | pairs for each unordered pair among all operand and result shapes, then one per axis of each shape for flattening | 0 | in port order compare each shape to later shapes in order, then invoke once |
| rule `table` | 0 | 0 | 0 | instructions in order |
| instruction `let` | 1 | 0 | 0 | evaluate and retain the result to table end |
| instruction `need` | 1 | 0 | 0 | evaluate and release the test after checking it |
| instruction `gives` | 1 | 0 | 0 | evaluate once, retain through all result comparisons, then release |
| result comparison | 1 per result | pairs(given,declared result) | 0 | compare in result order |
| instruction `open` | 1 | 0 | 16 | retain the new shape `[2]` to table end |
| instruction `emit` | 1 | 0 | 8 per active counted round | one round when uncounted, else one per result, in order |
| argument `view` | 1 per round | for a materialized group list, one per source axis plus N(groups) plus the sum of N(group) over its groups, else zero | 0 | evaluate groups and retain through invocation |
| argument `scalar` | 1 per round | 0 | 0 | evaluate, check conversion and retain through invocation |
| invocation | 1 per round | 0 | 0 | after all arguments in order, then release arguments and round index |
| numerics `elementwise` | 0 | 0 | 0 | no expression |
| numerics `reduction` | 1 | 0 | 0 | evaluate the length once with just the original shapes and settings, then release |
| numerics `recurrence` | 0 | 0 | 0 | no expression |
| numerics `softmax_like` | 0 | 0 | 0 | no expression |
| numerics `opaque` | 0 | 0 | 0 | no expression |

**Counting examples.** These isolate the counters without registering a definition or running a body.

- No operands or settings, one result of shape `[1]`. Bind `each(range(int(128)), range(int(128)))` by `let`, then bind `each(range(int(256)), equal(local(0), local(0)))` by another `let`. End with `gives declared` and `emit none []`. Each equality adds 128 immediate pairs. The totals are 116495 operations, 1037 visits and 400456 peak live bytes.
- For `match` with 510 operands of 256 unit axes each, one result of shape `[1]` and no settings, the initial shapes take `8 × (510 × 257 + 2)` = 1048576 bytes. The use takes two visits and two operations. Adding one absent optional setting, one literal handle or one common handle brings the initial size to 1048584 bytes. Each case stops before the first visit.
- For the expression alone with no ports and one open length setting, `each(range(mod(setting(0), int(2))), local(0))` evaluates its body once. The totals are 6 visits, 6 operations and 56 peak live bytes.

These examples test one counter at a time. The counters have no field in the record. The byte comparison includes one byte over even though whole values use multiples of eight.

| Counter | Passes | Refused with `LimitExceeded`, reason `count or length` |
|---|---:|---:|
| `rule_operations` | 4194304 | 4194305 |
| `rule_visits` | 2097152 | 2097153 |
| `rule_live_bytes` | 1048576 | 1048577 |

### 13.5 Private test operations

`mf.test/emit@1`, `mf.test/same@1` and the fault `WriteRefused` stand only in the worked record of `examples-v1.txt`. No published profile holds them. They are no registration of the inventory operation `emit`.

## 14 Learning

A learning rule, a training site and a training root have their own format, learning/1, with its own schema. It is not published yet, so nothing may be written with it. Its three contexts and the first fields of each of its tuples stand in `[learning]`: the learning schema digest, the profile text, the schema digest, in this order. For this format they are `air-se/3` and the digest of section 1.1, once.

Its records name records of this format by their ordered digests: M for the rule of an operation, R for the rule of a region boundary, D for a site, R for a training root. They number the parameters by position and the rows by first visit of the walk of section 10.1, that is when a row is reached, not when it is appended. A learning record never changes a digest here, and never adds, drops or reorders a row.

## 15 Interface bytes

Two functions return bytes, not digests. A client names the profile and the schema when it asks.

- `signature_v3(profile, schema, inputs, results)`: the tuple `boundary_signature` with the kind `signature`. The ports stand in order, without the strict token. The scope has the lengths in the order of first use in the inputs, then in the results.
- `state_spec_v3(profile, schema, state)`: the same tuple with the kind `state`, no inputs and one result, the port of type `state` with its role.

A source of a length cannot be seen in these bytes alone. The caller checks it against the enclosing signature or region. The older interface with the context `mf-air boundary signature 1` stays as it is for its clients. One client uses one of the two. Neither is chosen by trying.

## 16 From air-se/2

A conversion makes a new record and keeps the old one. Both roots are written down. Equal names prove nothing. What cannot be recovered is not guessed, and the old record stays readable.

| air-se/2 | air-se/3 |
|---|---|
| packed setting words | typed settings, section 6.2 |
| shift and axis of `roll` in one word | `axis` u8 and `shift` i32, from -2^23 to 2^23 - 1 |
| `const` with one word for all elements | the bits of every element. f64 and i64 have all 64 bits |
| masks of axes | `axes`, a list. From a mask: increasing order |
| `reduction(0)` | the expression for the reduced axes |
| `numerics` and `commutes` beside M | inside M |
| fault classes beside M | inside M |
| the test field `test_form` | does not exist |
| lengths with names | numbers and sources |
| `Tensor[]` refused where a scalar is asked | one form, `[]` |
| legacy limit of split children | 1 to 2^32, and the limit of ports for one row |
| tuple and projection nodes | no node, ports |
| weights | parameters with the role `parameter(slot, instance)`, so a design with weights has a root |
| `f32[65536,65536,65536,65536,0]` accepted or refused by the order of its axes | refused with `ProductTooLarge`. The old record keeps its reader |
| a State read as a plain value | refused (section 4.10) |

A NaN in the condition of `where`, the order of sums, the single rounding of each step and the f64 working format are the same in both.

## 17 Weight formats

Four rules unpack stored weights inside a program. They are ordinary definitions of `definitions-v1.txt` and use only operations of version 1. The record that says how packed bytes lie in a file is `packed_layout@1` in `schemas/air-storage`.

| Definition | Operands | Settings | Result |
|---|---|---|---|
| `digits@1` | words[R, P] of u8, u16, u32 or u64 | base, count of digits in a word, `high` (the first digit is the highest), `twos` | codes i64[R, C] |
| `bits@1` | bytes u8[R, P] | width 1 to 32, `twos` | codes i64[R, C] |
| `group_dequantize@1` | codes S[R, C], zero points S[R, G], scales F[R, G] | group g | F[R, C] |
| `codebook@1` | tables E[M, J, K, D], indices u32[R, B, M] | none | F[R, C] |
| `codebook_scaled@1` | the same and a scale E[R] for each row | none | F[R, C] |

- Every row begins with a new word or byte. For one stream over the whole tensor use R = 1 and a `reshape`.
- (P - 1) x count < C <= P x count. 8 x P - C x width is 0 to 7. (G - 1) x g < C <= G x g. (B - 1) x D < C <= B x D. Else `ShapeMismatch`.
- `twos` needs a base 2^w with w from 1 to 32, else `SettingInvalid`.
- `group_dequantize` takes (q - z) without overflow, casts its size exactly to F, multiplies by the scale and rounds once to F. A difference that F cannot hold is `NotExact`.
- `codebook`: J is 1 (one table for all blocks) or B (one for each block). M tables stand in one tensor, made with `stack` if they are stored one by one. The first table entry is widened exactly, each next one is added in order with one rounding to F, then the scale is multiplied with one rounding. F is f32 or f64, E is f32, bf16 or f16, so that widening is always exact.
- An index outside a table is `IndexOutside`.
- The codes, tables and scales are stored, not computed in the run. For packed layouts, a file reader checks the rules in section 19 of `schemas/air-storage`. A file reader also refuses a group scale that is not finite or not above 0, a codebook table word or row scale that is not finite, and a decoded value that is not finite. A program does not check these.

## 18 What is not decided or not here

- The learning format (14). The numeric rule of a quantizer that rounds in the run: it is built by definitions from `cast@2` and is not registered here.
- Nodes that nobody reads are refused by the SDK when a design is finished. That is a rule for authors and no rule of this format. A record of another writer drops them after all checks.
- Timing fields, delivery of events, the test envelope of the private writer, dynamics and interactions of several models, and any claim that a converted model is as good as its source.
