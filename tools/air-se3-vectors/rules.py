"""Select conditions, never a phase inferred from a refusal name or family."""
from types import SimpleNamespace

from schema_data import SPEC, STORAGE


class Rule(str):
    """A JSON answer retaining the matched TOML row during construction."""
    def __new__(cls, schema, row):
        obj = super().__new__(cls, row['name']+'/'+row['reason'])
        obj.schema = schema
        obj.phase = row.get('phase')
        obj.name = row['name']
        obj.reason = row['reason']
        return obj


def registry():
    # The frozen "when" clauses distinguish definition, use and program
    # even when the wire answer has the same name and reason in all three.
    rules = {}
    def bind(schema, spec, conditions):
        rows = list(spec['refusal'])
        for key,prefix in conditions.items():
            row, = [r for r in rows if r['when'].startswith(prefix)]
            assert key not in rules
            rows.remove(row)
            rules[key] = Rule(schema,row)
        assert not rows

    bind('air', SPEC, {
        'exchange_size': 'The input is longer than exchange_bytes.',
        'profile': 'The profile text is not the one',
        'schema': 'The schema digest is not the one',
        'count_limit': 'An encoded value exceeds text, rule_text,',
        'short': 'A count or a length asks for',
        'field_count': 'A tuple does not have the number',
        'field_length': 'A fixed-size field has another length, or',
        'tag': 'An unknown tag.',
        'boolean': 'A Boolean byte other than 0 and',
        'text': 'Bytes that are not valid UTF-8, or',
        'duplicate': 'An entry of a set or of',
        'order': 'The entries of a set or of',
        'spelling': 'A value has a second spelling, and',
        'entry_digest': 'The digest of an entry is not',
        'missing_digest': 'A digest that no entry of the',
        'cycle': 'A record reaches itself.',
        'surplus': 'An entry that the root does not',
        'form': 'Type rule and semantics are not one',
        'binders': 'Element variables, unit classes or lengths do',
        'rule': 'A table is untyped or incomplete,',
        'defaults': 'A default does not have the type',
        'dependencies': 'The list is not exactly the digests',
        'claim': 'The whole-call claim is not the computed',
        'signature_unbound': 'A length has no source, or its',
        'signature_multiple': 'A length has two sources, or a',
        'signature_empty': 'A range holds no length.',
        'signature_shape': 'In a signature a divisor below 1,',
        'signature_product': 'In a signature the product of a',
        'signature_spelling': 'In a signature a conditioned constraint without',
        'signature_operation': 'A type that may not stand at a signature port.',
        'signature_role': 'A signature port has a role other',
        'signature_dangling': 'A length number in a signature',
        'signature_unit': 'A signature port has a unit',
        'signature_floor': 'A signature port has a floor',
        'definition_limit': 'A metadata list or shape generated while checking a definition',
        'signature_count': 'A repeat or emit count in a definition',
        'operation': 'An operation or a form this profile',
        'count': 'Another number of operands, results, children or',
        'role': 'A role where it may not stand,',
        'setting': 'A setting of another type, outside its',
        'repeated_axis': 'One axis stands twice in a setting',
        'dangling': 'A result port, a parameter or a',
        'element': 'An element type outside the domain of',
        'unit': 'A unit where none is allowed, or',
        'floor': 'A floor on a type that has',
        'shape': 'Two lengths, two ranks or two types',
        'axis': 'A named axis is not there.',
        'elements': 'The number of elements is proven different.',
        'permutation': 'The list is no permutation of the',
        'outside': 'The index of a switch is proven',
        'row_unbound': 'A row or a call leaves a',
        'row_multiple': 'A row or a call gives one',
        'use_empty': 'A use fixes a limit so that',
        'product': 'A product of lengths leaves i64, also',
        'state': 'A State used as a plain value',
        'key': 'A Key or a State holding a',
        'token': 'A token lost, used twice, or in',
        'strict': 'A strict port where none belongs, or',
        'numbering': 'Lengths of a region do not follow',
        'scope_spelling': 'In a scope or in entry a',
        'rule_limit': 'A generated metadata list or shape exceeds rule_items',
        'ties': 'More than constraint_only_lengths lengths stand only in',
        'nesting': 'More than region_depth levels of regions.',
        'promise_right': 'A used definition has a body promise',
        'key_right': 'A definition opens or makes a Key',
        'program_unbound': 'A free length of the program comes',
        'open_program': 'A program with an element variable, or',
    })
    bind('storage', STORAGE, {
        'number': 'A number has more than ten bytes,',
        'object_short': 'A length or a count asks for',
        'object_surplus': 'Bytes are left over.',
        'flag': 'An option number or a byte of',
        'storage_limit': 'A count, a depth or a size',
        'header': 'Another header, envelope text, packing or profile.',
        'kind': 'A kind that is refused or unknown,',
        'missing_object': 'A named object is not there.',
        'object_digest': 'The bytes of an object do not',
        'root': 'A rebuilt digest is not the one',
        'object_cycle': 'An object reaches itself.',
        'dictionary': 'A list of a page is not',
        'cut': 'A page ends at another place than',
        'tree': 'Wrong level count, a total that is',
        'link': 'A link of the wrong kind, a',
        'row_order': 'The rows are not in the canonical',
        'strict_storage': 'A strict bit, an omitted link or',
        'instance': 'The instance option and the typed attributes',
        'meaning': 'The form is not the one of',
        'summary': 'The summary is not the computed one.',
        'manifest': 'Parents or attachments are repeated, attachments are',
        'layout_record': 'A field of the record has a',
        'layout_word': 'A word of base^count or more.',
        'layout_filling': 'Filling that is not zero.',
        'layout_size': 'Another number of bytes than the layout',
        'layout_range': 'A value outside the declared range.',
        'layout_digest': 'Another digest of the stored bytes or',
    })
    return SimpleNamespace(**rules)


R = registry()
