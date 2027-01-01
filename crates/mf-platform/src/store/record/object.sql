CREATE TABLE object (
 domain INTEGER REFERENCES domain, digest BLOB CHECK(length(digest)=32),
 kind TEXT NOT NULL CHECK(kind IN ('blob','manifest','air-segment','air-region','air-parameters','air-rows','air-list','air-gaps','air-meaning')),
 bytes INTEGER NOT NULL CHECK(bytes>=0), born INTEGER NOT NULL,
 backing INTEGER NOT NULL UNIQUE DEFAULT (random() & 9223372036854775807),
 PRIMARY KEY(domain,digest)
) STRICT;
