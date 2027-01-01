# Project adoption

Apply the contract encoding and negotiation rules. Only the versions and
platforms below are supported. Refuse a different version (Version), an
unknown platform tag (UnknownEnum) and invalid framing as in the common
codec. Validate before use, including on a retry. A digest identifies data.
It grants no rights.

## DirectoryIdentity@1

Check the peer and session first (Denied). The picker or CLI passes an open
directory handle from the same OS account by SCM_RIGHTS over the Unix socket
or DuplicateHandle on Windows. Refuse a path or absent handle (HandleRequired)
and a non-directory handle (NonDirectory). The daemon reads the identity from
the received handle. Never trust client identity fields.

| Platform sum | device (u64) | file (u64) |
| --- | --- | --- |
| Unix, tag 0 | fstat st_dev | fstat st_ino |
| Windows, tag 1 | GetFileInformationByHandle volume serial number | file index high word shifted left 32 bits, OR low word |

Both sum cases have empty payloads. Preserve the OS bit patterns, extending
narrower values with zeroes. Refuse unavailable or lossy identifiers
(IdentityUnavailable). Retain the handle. On each use check the directory
again and refuse a changed identity (DirectoryChanged). Resolve relative
components under the retained handle. Refuse traversal and symlink or
reparse redirection, and unexpected hard links on writes (UnsafePath).

## Preview@1 and Consent@1

The unversioned Preview and Consent tuples in ProjectView and Adopt keep
their bytes. For each standalone record prepend the version field to the
same fields in the same order, updating the tuple count. There is no inner
tuple around those fields. The schema names PreviewRecord and ConsentRecord
distinguish these records from the tuples. Their only wire names are
Preview@1 and Consent@1.

Use ObjectType::BLOB.id_of on the complete canonical bytes in each row.

| Field | Record |
| --- | --- |
| DirectoryGrant.identity | DirectoryIdentity@1 |
| Preview.manifest when present, Binding.manifest | ProjectManifest@1 |
| Consent.preview | Preview@1 |
| Binding.consent | Consent@1 |

Check the live grant and the approved scope, including site and project
(Denied). Compare the preview's directory identity with the retained
directory's recomputed ID (DirectoryChanged), then its grant handle and
site with the live DirectoryGrant (GrantChanged). Recompute the preview ID
and compare it to Consent.preview (PreviewChanged). Thus the preview digest
binds the complete DirectoryGrant, including both identity and handle.
Require explicit approval of this preview, the exact grant set and the
create_manifest flag. Compare the recomputed consent ID to that approval
and, when checking a binding, to Binding.consent (ConsentChanged). Check
the bound directory and project against the same preview (BindingChanged).
Any change invalidates the approval. Show a fresh preview before asking
for consent again.

## Portable manifest

All product writes inside a project stay under the root's .masterforge/
folder. Show both .masterforge/ and .masterforge/project in the creation
preview. Preserve existing files and user paths. Create only after explicit
approval with create_manifest true (ConsentRequired). Use exclusive create.
Replace only by compare-and-swap against the expected revision and manifest
(StaleHead). An interrupted export leaves the prior version intact.

The file .masterforge/project has no extension. It contains exactly one
canonical ProjectManifest@1 as defined in project.toml. Export returns
these same bytes without a wrapper. Only the UUID, revision, features,
pinned references and environment lock digest travel. Keep local IDs,
grants, bookmarks and credentials out. Refuse secret-bearing or unpinned
external locators on export (UnsafeLocator). A changed layout needs a new
version.

Read bounded data only. Never run project code or load repository settings.
For an unsupported version or required feature (UnsupportedManifest), an
invalid or over-budget file (InvalidManifest), a collision (NameCollision)
or a moved directory (DirectoryChanged), offer read-only recovery. A file
one byte short and a file with one extra trailing byte both give
InvalidManifest. Never use a prefix, adopt the file or silently rewrite it.
A copied project ID needs explicit rebind or fork (DuplicateProject).
List missing, moved, permission-denied and changed references separately.
