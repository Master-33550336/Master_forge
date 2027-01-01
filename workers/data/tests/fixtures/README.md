# Prepared record inputs

Each source uses split `train`, ordinal zero first, a revision equal to the
blob ID of the concatenated source bytes, and half-open source byte ranges.
Physical file boundaries never start a new row. Keep delimiters in raw spans.
Use identity normalization and no rejection filter. Keep malformed rows in
quarantine and leave an unframeable tail out of the framed count.

* Concatenate `text.0` and `text.1`. Read UTF-8 lines with LF or CRLF.
  The two files split a code point. The last CR lacks an LF, so quarantine its row.
* Concatenate `numbers.0` and `numbers.1`. Each row is a finite `f32`
  matrix of shape [2, 2] in little-endian row-major order. The two files
  split a word. Read `short.f32` separately under the same schema.
* Read `fields` as lines with the field names in `schema` in order.
  The schema reference is the blob ID of that entire file, including LF.
  A tab separates two optional byte strings. A single minus sign means
  missing. An empty field is present. Also try the first row with the
  reference from a schema with the two names reversed.
