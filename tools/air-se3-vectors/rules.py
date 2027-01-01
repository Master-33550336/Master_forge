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
        'rule': 'A rule is untyped or incomplete,',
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
        'definition_limit': 'A reached generated metadata list or shape exceeds rule_items',
        'signature_count': 'A repeat or emit count is outside 1 through results',
        'setting_overflow': 'A reached integer setting read cannot be represented as i64.',
        'item_overflow': 'A member of a reached numbers setting read cannot be represented as i64.',
        'negative_range': 'A reached range end is negative.',
        'bad_index': 'A reached at index is not a position in its list.',
        'bad_stride': 'A reached stride index is not a position in its list.',
        'not_found': 'A reached find has no matching item.',
        'add_overflow': 'The result of a reached add is outside i64.',
        'sub_overflow': 'The result of a reached sub is outside i64.',
        'bad_divisor': 'The divisor of a reached mod is less than one.',
        'negative_exponent': 'The exponent of a reached power is negative.',
        'power_overflow': 'A reached power with a nonnegative exponent has a result outside i64.',
        'negative_field': 'The field of a reached bits is negative.',
        'negative_start': 'The starting bit of a reached bits is negative.',
        'negative_count': 'The count of a reached bits is negative.',
        'bit_start': 'After the sign checks of a reached bits, the starting bit is 64 or greater, even for a count of zero.',
        'bit_count': 'After the sign and start checks of a reached bits, the count exceeds 64 minus the starting bit.',
        'negative_extent': 'The extent of a reached digit is negative.',
        'negative_step': 'The step of a reached digit is negative.',
        'negative_axis': 'A reached gives produces a negative axis length.',
        'negative_reduction': 'A reached reduction length is negative.',
        'empty_domain': 'Section 6.6.1 proves that the signature admits no assignment.',
        'proof_limit': 'Checking one definition would exceed proof_steps in section 6.6.1.',
        'operation': 'An operation or a form this profile',
        'count': 'Another number of operands, results, children or settings than the signature gives, or a repeat or emit count at row step 5',
        'open_count': 'At row step 5 a repeat or emit count remains an open expression',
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
