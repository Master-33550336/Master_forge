"""Directory observations, approval bindings and portable manifest bytes."""
from copy import deepcopy

from audit import fields, read, require
from examples import encode, scalar
from schema import blake3, frame


def blob(data):
    # Blob IDs use length prefixes without the tuple count.
    return '0x' + blake3(frame([b'mf-object/1 blob', data])[8:]).hex()


def wire(t, value):
    raw = encode(t, value)
    require(read(t, raw, set(), t) == value, t)
    if t in ('PreviewRecord', 'ConsentRecord'):
        name = t.removesuffix('Record')
        require(fields(raw) == [(name + '@1').encode(), *fields(encode(name, value))], t)
    return raw


def case(name, check, inputs, disposition, **expected):
    return dict(case=name, check=check, inputs=inputs, disposition=disposition, expected=expected)


def directories(unix, windows):
    # The same numbers on both platforms isolate the platform tag in the ID.
    device, high, low = 0xf1234567, 0xfedcba98, 0x89abcdef
    stat = dict(platform='Unix', st_dev=device, st_ino=(high << 32) | low)
    info = dict(platform='Windows', volume_serial=device, file_index_high=high, file_index_low=low)
    for observed, raw in [(stat, unix), (info, windows)]:
        platform = observed['platform']
        require(raw == wire('DirectoryIdentity', dict(platform=[platform], device=device,
                                                      file=(high << 32) | low)), platform)
        yield case('directory_' + platform.lower(), 'directory',
                   dict(handle='directory', observed=observed), 'Accepted',
                   identity_hex=raw.hex(), object_id=blob(raw))
    require(blob(unix) != blob(windows), 'directory platform')
    for name, inputs, disposition in [
        ('non_directory', dict(handle='file'), 'NonDirectory'),
        ('absent_handle', dict(handle=None), 'HandleRequired'),
        ('path_only', dict(handle='path'), 'HandleRequired'),
        ('unavailable', dict(handle='directory', observed=None), 'IdentityUnavailable'),
        ('wrong_peer', dict(handle='directory', peer_approved=False), 'Denied'),
        ('changed_identity', dict(handle='directory', retained_id=blob(unix),
                                  observed=dict(stat, st_ino=stat['st_ino'] + 1)), 'DirectoryChanged'),
    ]:
        yield case(name, 'directory', inputs, disposition)


def approvals(unix, windows, manifest, project):
    grant, extra, other = sorted(scalar('handle', name)[0] for name in ('directory', 'data', 'other'))
    live = dict(grant=grant, identity=blob(unix), site=blob(b'site'))
    preview = dict(directory=live, manifest=blob(manifest), proposed=project, changes=[], collisions=[])
    consent = dict(preview=blob(wire('PreviewRecord', preview)), grants=[grant, extra], create_manifest=False)
    approved = blob(wire('ConsentRecord', consent))
    other_preview = blob(wire('PreviewRecord', dict(preview, changes=['new change'])))
    other_consent = blob(wire('ConsentRecord', dict(consent, grants=[grant, other])))
    binding = dict(project=project, directory=live, revision=7, manifest=blob(manifest), consent=approved)
    state = dict(live_directory_hex=wire('DirectoryGrant', live).hex(), identity_hex=unix.hex(),
                 approved_id=approved)
    # Do not share mutable directories or projects between the three records.
    baseline = dict(preview=deepcopy(preview), consent=consent, binding=deepcopy(binding),
                    approved_id=approved)
    for name, path, replacement, disposition in [
        ('unchanged', None, None, 'Accepted'),
        ('preview_digest', 'consent.preview', other_preview, 'PreviewChanged'),
        ('preview_contents', 'preview.changes', ['new change'], 'PreviewChanged'),
        ('identity', 'preview.directory.identity', blob(windows), 'DirectoryChanged'),
        ('handle', 'preview.directory.grant', other, 'GrantChanged'),
        ('site', 'preview.directory.site', None, 'GrantChanged'),
        ('grants', 'consent.grants', [grant, other], 'ConsentChanged'),
        ('create_flag', 'consent.create_manifest', True, 'ConsentChanged'),
        ('approval', 'approved_id', other_consent, 'ConsentChanged'),
        ('binding_consent', 'binding.consent', other_consent, 'ConsentChanged'),
        ('binding_identity', 'binding.directory.identity', blob(windows), 'BindingChanged'),
        ('binding_handle', 'binding.directory.grant', other, 'BindingChanged'),
        ('binding_site', 'binding.directory.site', None, 'BindingChanged'),
        ('binding_catalog', 'binding.project.catalog_id', 42, 'BindingChanged'),
        ('binding_uuid', 'binding.project.uuid', scalar('uuid', 'other project')[0], 'BindingChanged'),
    ]:
        values = deepcopy(baseline)
        if path:
            *parents, field = path.split('.')
            target = values
            for key in parents:
                target = target[key]
            require(target[field] != replacement, name)
            target[field] = replacement
        p = wire('PreviewRecord', values['preview'])
        c = wire('ConsentRecord', values['consent'])
        b = wire('Binding', values['binding'])
        inputs = dict(state, preview_hex=p.hex(), consent_hex=c.hex(), binding_hex=b.hex(),
                      approved_id=values['approved_id'])
        yield case(name, 'binding', inputs, disposition, changed=path, preview_id=blob(p), consent_id=blob(c))

    creation = dict(preview, manifest=None, changes=['.masterforge/', '.masterforge/project'])
    p = wire('PreviewRecord', creation)
    for allowed in (True, False):
        c = wire('ConsentRecord', dict(consent, preview=blob(p), create_manifest=allowed))
        inputs = dict(state, preview_hex=p.hex(), consent_hex=c.hex(), approved_id=blob(c))
        yield case('create' if allowed else 'create_without_flag', 'create', inputs,
                   'Accepted' if allowed else 'ConsentRequired', preview_id=blob(p), consent_id=blob(c))


def manifests(raw):
    yield case('exact_file', 'manifest', dict(file_hex=raw.hex()), 'Accepted',
               read_only_recovery=False, object_id=blob(raw), export_hex=raw.hex())
    for name, data, reason, disposition in [
        ('one_byte_short', raw[:-1], 'impossible length', 'InvalidManifest'),
        ('trailing_byte', raw + b'\x00', 'trailing byte', 'InvalidManifest'),
        ('unsupported_version', frame([b'ProjectManifest@2', *fields(raw)[1:]]), 'version', 'UnsupportedManifest'),
    ]:
        try:
            read('ProjectManifest', data, set(), 'ProjectManifest')
        except ValueError as error:
            require(str(error) == reason, name)
        else:
            raise ValueError('accepted ' + name)
        yield case(name, 'manifest', dict(file_hex=data.hex()), disposition, read_only_recovery=True)


def adoptions(positive):
    identities = {r['value']['platform'][0]: bytes.fromhex(r['hex']) for r in positive
                  if r['record'] == 'DirectoryIdentity'}
    unix, windows = identities['Unix'], identities['Windows']
    project = dict(catalog_id=41, uuid=scalar('uuid', 'project')[0])
    manifest = wire('ProjectManifest', dict(uuid=project['uuid'], revision=7, features=[],
                                            references=[], environment=blob(b'environment lock')))
    yield from directories(unix, windows)
    yield from approvals(unix, windows, manifest, project)
    yield from manifests(manifest)
