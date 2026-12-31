"""The reader selects frozen rows by check phase and wire answer (§13.1, storage §15).

No writer aliases, conditions, or rule objects participate in this lookup.
"""
import tomllib

from schema_data import AIR, STORE


class Answer(str):
    def __new__(cls,schema,row):
        answer = super().__new__(cls,row['name']+'/'+row['reason'])
        answer.schema = schema
        answer.phase = row.get('phase')
        answer.name = row['name']
        answer.reason = row['reason']
        return answer


def table(directory):
    with (directory/'v1.toml').open('rb') as source:
        return tomllib.load(source)['refusal']


def select(rows,schema):
    def lookup(phase,name,reason):
        match, = [r for r in rows if (r.get('phase'),r['name'],r['reason'])==(phase,name,reason)]
        return Answer(schema,match)
    return lookup


air = select(table(AIR),'air')
storage = select(table(STORE),'storage')


class R:
    exchange_size = air(1,'LimitExceeded','exchange bytes')
    profile = air(1,'ProfileUnknown','profile')
    schema = air(1,'ProfileUnknown','schema')

    count_limit = air(2,'LimitExceeded','count or length')
    short = air(2,'Malformed','short')
    field_count = air(2,'Malformed','field count')
    field_length = air(2,'Malformed','field length')
    tag = air(2,'Malformed','tag')
    duplicate = air(2,'Duplicate','entry')
    order = air(2,'NotCanonical','order')
    spelling = air(2,'NotCanonical','spelling')

    entry_digest = air(3,'DigestMismatch','entry')
    missing_digest = air(3,'Dangling','digest')
    cycle = air(3,'Cyclic','digest')
    surplus = air(3,'Surplus','entry')

    form = air(4,'DefinitionInvalid','form')
    binders = air(4,'DefinitionInvalid','binders')
    defaults = air(4,'DefinitionInvalid','defaults')
    signature_operation = air(4,'Unsupported','operation')
    signature_role = air(4,'PortMismatch','role')
    signature_dangling = air(4,'Dangling','port')
    signature_unit = air(4,'UnitMismatch','unit')
    signature_floor = air(4,'FloorMismatch','floor')
    signature_count = air(4,'PortMismatch','count')
    signature_unbound = air(4,'ShapeMismatch','unbound length')
    signature_multiple = air(4,'ShapeMismatch','multiple length sources')
    signature_empty = air(4,'ShapeMismatch','empty range')
    signature_shape = air(4,'ShapeMismatch','shape')
    signature_product = air(4,'ProductTooLarge','i64')
    rule = air(4,'DefinitionInvalid','rule')
    dependencies = air(4,'DefinitionInvalid','dependencies')
    claim = air(4,'DefinitionInvalid','claim')

    operation = air(5,'Unsupported','operation')
    role = air(5,'PortMismatch','role')
    count = air(5,'PortMismatch','count')
    dangling = air(5,'Dangling','port')
    element = air(5,'Unsupported','element type')
    unit = air(5,'UnitMismatch','unit')
    floor = air(5,'FloorMismatch','floor')
    shape = air(5,'ShapeMismatch','shape')
    product = air(5,'ProductTooLarge','i64')
    row_unbound = air(5,'ShapeMismatch','unbound length')
    row_multiple = air(5,'ShapeMismatch','multiple length sources')
    use_empty = air(5,'ShapeMismatch','empty range')
    scope_spelling = air(5,'NotCanonical','spelling')
    setting = air(5,'SettingInvalid','type')
    repeated_axis = air(5,'AxisRepeated','axes')
    axis = air(5,'AxisMissing','axis')
    outside = air(5,'SwitchIndexOutside','index')
    state = air(5,'StateMisused','state')
    key = air(5,'KeyReused','key')
    token = air(5,'TokenMisused','token')
    strict = air(5,'OrderMismatch','strict')
    numbering = air(5,'NotCanonical','numbering')
    nesting = air(5,'LimitExceeded','nesting')
    promise_right = air(6,'NotApproved','promise')
    key_right = air(6,'NotApproved','key')
    program_unbound = air(7,'ShapeMismatch','unbound length')
    open_program = air(7,'Unsupported','open program')

    number = storage(None,'Malformed','number')
    object_short = storage(None,'Malformed','short')
    object_surplus = storage(None,'Malformed','surplus')
    flag = storage(None,'Malformed','flag')
    storage_limit = storage(None,'LimitExceeded','limit')
    header = storage(None,'Unsupported','header')
    kind = storage(None,'Unsupported','kind')
    missing_object = storage(None,'Missing','object')
    object_digest = storage(None,'DigestMismatch','object')
    object_cycle = storage(None,'Cyclic','object')
    root = storage(None,'DigestMismatch','root')
    dictionary = storage(None,'NotCanonical','dictionary')
    cut = storage(None,'NotCanonical','cut')
    tree = storage(None,'NotCanonical','tree')
    link = storage(None,'NotCanonical','link')
    row_order = storage(None,'NotCanonical','order')
    strict_storage = storage(None,'NotCanonical','strict')
    instance = storage(None,'NotCanonical','instance')
    meaning = storage(None,'NotCanonical','meaning')
    summary = storage(None,'NotCanonical','summary')
    manifest = storage(None,'NotCanonical','manifest')
    layout_record = storage(None,'LayoutRefused','record')
    layout_size = storage(None,'LayoutRefused','size')
    layout_digest = storage(None,'LayoutRefused','digest')
    layout_word = storage(None,'LayoutRefused','word')
    layout_filling = storage(None,'LayoutRefused','filling')
    layout_range = storage(None,'LayoutRefused','range')
