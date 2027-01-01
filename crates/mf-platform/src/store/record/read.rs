use super::*;

// Charge data expanded through dictionary references and repeated pages
// before copying. An object-byte limit alone does not bound that work.
struct Allowance(usize);
impl Allowance {
    fn take(&mut self, n: usize) -> Result<()> {
        self.0 = self.0.checked_sub(n).ok_or(Error::Limit)?;
        Ok(())
    }
    fn copies<T>(&mut self, n: usize) -> Result<()> {
        self.take(
            n.checked_mul(std::mem::size_of::<T>())
                .ok_or(Error::Limit)?,
        )
    }
    fn port(&mut self, b: &[u8]) -> Result<()> {
        self.copies::<Data>(1)?;
        self.take(b.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Profile,
    Meaning,
    Region,
    Code,
    Component(u64),
    Children,
    Links(bool),
    Summary,
    Page(ObjectType, usize),
}
impl Kind {
    fn physical(self) -> ObjectType {
        match self {
            Self::Meaning => ObjectType::AIR_MEANING,
            Self::Region => ObjectType::AIR_REGION,
            Self::Page(t, 0) => t,
            Self::Page(..) => ObjectType::AIR_LIST,
            _ => ObjectType::BLOB,
        }
    }
    fn auxiliary(self) -> Option<u64> {
        match self {
            Self::Component(_) => Some(0),
            Self::Children => Some(1),
            Self::Links(false) => Some(2),
            Self::Links(true) => Some(3),
            Self::Summary => Some(6),
            _ => None,
        }
    }
}
type Edge = (ObjectId, Kind);
#[derive(Debug)]
struct Tree {
    count: usize,
    top: Option<(ObjectId, usize, u64)>,
    empty: u8,
}
impl Tree {
    fn parse(
        r: &mut Cursor<'_>,
        ty: ObjectType,
        limit: usize,
        edges: &mut Vec<Edge>,
    ) -> Result<Self> {
        let count = r.count(limit)?;
        if count == 0 {
            return Ok(Self {
                count,
                top: None,
                empty: r.byte()?,
            });
        }
        let level = r.n()?;
        if level > 8 {
            return Err(Error::Limit);
        }
        let id = r.id()?;
        edges.push((id, Kind::Page(ty, level as usize)));
        Ok(Self {
            count,
            top: Some((id, level as usize, r.n()?)),
            empty: 0,
        })
    }
}
#[derive(Debug)]
struct Head {
    boundary: Data,
    parameters: Tree,
    exits: ObjectId,
    rows: Tree,
    gaps: Tree,
    summary: ObjectId,
}
#[derive(Clone, Debug)]
struct WireLink {
    key: u64,
    port: Option<u64>,
    schema: Data,
}
#[derive(Debug)]
enum Value {
    Plain,
    Component(ObjectId),
    Children(Vec<ObjectId>),
    Links(Vec<WireLink>),
    Summary(Vec<Data>, Summary),
    Head(Box<Head>),
    Parameters(Vec<Data>),
    Rows(Vec<Packed>),
    Gaps(Vec<u64>),
    List(Vec<(ObjectId, u64)>),
    Meaning(Data, Vec<(ObjectId, [u8; 32])>),
}

fn language(
    r: &mut Cursor<'_>,
    codec: &impl Fn(&str, &[u8]) -> Result<()>,
    kind: &str,
) -> Result<Data> {
    let bytes = r.blob()?;
    codec(kind, bytes)?;
    Ok(bytes.to_vec())
}

fn dictionary<T: Ord>(values: &[T], indices: impl IntoIterator<Item = u64>) -> Result<()> {
    if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
        return Err(DICT);
    }
    let mut next = 0;
    for i in indices {
        if i > next {
            return Err(DICT);
        }
        if i == next {
            next += 1;
        }
    }
    if next != values.len() as u64 {
        return Err(DICT);
    }
    Ok(())
}

fn page(
    work: &mut Allowance,
    r: &mut Cursor<'_>,
    ty: ObjectType,
    codec: &impl Fn(&str, &[u8]) -> Result<()>,
    edges: &mut Vec<Edge>,
) -> Result<Value> {
    if ty == ObjectType::AIR_GAPS {
        let mut gaps = Vec::new();
        while !r.0.is_empty() {
            if gaps.len() >= ROWS {
                return Err(Error::Limit);
            }
            gaps.push(r.n()?);
        }
        return Ok(Value::Gaps(gaps));
    }
    if ty == ObjectType::AIR_PARAMETERS {
        let types = r.many(PORTS, |r| language(r, codec, "type"))?;
        let entries = r.many(PORTS, |r| {
            Ok((
                r.n()?,
                language(r, codec, "role")?,
                language(r, codec, "option(text(text))")?,
            ))
        })?;
        r.end()?;
        dictionary(&types, entries.iter().map(|p| p.0))?;
        for (i, role, name) in &entries {
            work.port(&types[*i as usize])?;
            work.take(32 + role.len() + name.len())?;
        }
        return Ok(Value::Parameters(
            entries
                .into_iter()
                .map(|(i, role, name)| tuple(&[&types[i as usize], &role, &name]))
                .collect(),
        ));
    }
    let operations = r.many(ROWS, Cursor::id)?;
    let results = r.many(MAX_OBJECT, |r| language(r, codec, "port"))?;
    let children = r.many(ROWS, Cursor::id)?;
    let inputs = r.many(ROWS, Cursor::id)?;
    edges.extend(operations.iter().map(|&id| (id, Kind::Component(0))));
    edges.extend(children.iter().map(|&id| (id, Kind::Children)));
    edges.extend(inputs.iter().map(|&id| (id, Kind::Links(false))));
    let rows = r.many(ROWS, |r| {
        let op = r.n()?;
        let ports = r.many(PORTS, Cursor::n)?;
        let attrs = language(r, codec, "attributes")?;
        let inst = r.flag()?.then(|| r.n()).transpose()?;
        let kids = r.n()?;
        let args = r.n()?;
        if instance(&attrs)? != inst {
            return Err(Error::Canonical("instance"));
        }
        Ok((op, ports, attrs, inst, kids, args))
    })?;
    r.end()?;
    dictionary(&operations, rows.iter().map(|v| v.0 / 2))?;
    dictionary(&results, rows.iter().flat_map(|v| v.1.iter().copied()))?;
    dictionary(&children, rows.iter().map(|v| v.4))?;
    dictionary(&inputs, rows.iter().map(|v| v.5))?;
    for i in rows.iter().flat_map(|row| &row.1) {
        work.port(&results[*i as usize])?;
    }
    Ok(Value::Rows(
        rows.into_iter()
            .map(|(op, ports, attributes, instance, kids, args)| Packed {
                operation: operations[(op / 2) as usize],
                strict: op % 2 == 1,
                results: ports
                    .into_iter()
                    .map(|j| results[j as usize].clone())
                    .collect(),
                attributes,
                instance,
                children: children[kids as usize],
                inputs: inputs[args as usize],
            })
            .collect(),
    ))
}

fn parse(
    work: &mut Allowance,
    kind: Kind,
    bytes: &[u8],
    codec: &impl Fn(&str, &[u8]) -> Result<()>,
) -> Result<(Value, Vec<Edge>)> {
    let mut r = Cursor(bytes);
    let mut edges = Vec::new();
    let mut outer = None;
    if let Some(k) = kind.auxiliary() {
        if r.blob()? != AUX {
            return Err(Error::Header);
        }
        r.profile()?;
        edges.push((profile(), Kind::Profile));
        if r.n()? != k {
            return Err(Error::Kind);
        }
        let payload = r.blob()?;
        outer = Some(r);
        r = Cursor(payload);
    }
    let value = match kind {
        Kind::Profile | Kind::Code => return Ok((Value::Plain, edges)),
        Kind::Region => {
            if r.take(7)? != HEADER {
                return Err(Error::Header);
            }
            r.profile()?;
            edges.push((profile(), Kind::Profile));
            let boundary = language(&mut r, codec, "region_boundary")?;
            let parameters = Tree::parse(&mut r, ObjectType::AIR_PARAMETERS, PORTS, &mut edges)?;
            let exits = r.id()?;
            edges.push((exits, Kind::Links(true)));
            let rows = Tree::parse(&mut r, ObjectType::AIR_ROWS, ROWS, &mut edges)?;
            let gaps = Tree::parse(&mut r, ObjectType::AIR_GAPS, ROWS, &mut edges)?;
            let summary = r.id()?;
            edges.push((summary, Kind::Summary));
            Value::Head(Box::new(Head {
                boundary,
                parameters,
                exits,
                rows,
                gaps,
                summary,
            }))
        }
        Kind::Component(target) => {
            if r.n()? != target {
                return Err(Error::Kind);
            }
            let id = r.id()?;
            edges.push((
                id,
                match target {
                    0 => Kind::Meaning,
                    1 => Kind::Region,
                    2 => Kind::Code,
                    _ => return Err(Error::Kind),
                },
            ));
            Value::Component(id)
        }
        Kind::Children => {
            let ids = r.many(PORTS, Cursor::id)?;
            edges.extend(ids.iter().map(|&id| (id, Kind::Component(1))));
            Value::Children(ids)
        }
        Kind::Links(_) => Value::Links(r.many(PORTS, |r| {
            let key = r.n()?;
            let port = (key & 1 != 0).then(|| r.n()).transpose()?;
            Ok(WireLink {
                key,
                port,
                schema: language(r, codec, "port")?,
            })
        })?),
        Kind::Summary => {
            let channels = r.many(PORTS, |r| language(r, codec, "channel"))?;
            let mut flag = || match r.byte()? {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(Error::Malformed("flag")),
            };
            Value::Summary(
                channels,
                Summary {
                    can_stop: flag()?,
                    nondeterministic: flag()?,
                },
            )
        }
        Kind::Page(ty, 0) => page(work, &mut r, ty, codec, &mut edges)?,
        Kind::Page(ty, level) => {
            let entries = r.many(ROWS, |r| Ok((r.id()?, r.n()?)))?;
            edges.extend(
                entries
                    .iter()
                    .map(|&(id, _)| (id, Kind::Page(ty, level - 1))),
            );
            Value::List(entries)
        }
        Kind::Meaning => {
            let record = language(&mut r, codec, "meaning")?;
            let form = r.n()?;
            let deps = r.many(MAX_OBJECT, |r| Ok((r.n()?, r.id()?)))?;
            r.end()?;
            let m = fixed::<17>(&record)?;
            let expected = fields(m[16])?;
            let invalid = Error::Canonical("meaning");
            if form > 3 || u64::from(tag(m[6])?) != form || deps.len() != expected.len() {
                return Err(invalid);
            }
            let mut checks = Vec::new();
            for ((k, id), e) in deps.into_iter().zip(expected) {
                let [kind, digest] = fixed(e)?;
                if k != u64::from(tag(kind)?) || k > 2 {
                    return Err(invalid);
                }
                edges.push((id, Kind::Component(k)));
                checks.push((id, digest.try_into().map_err(|_| SHORT)?));
            }
            Value::Meaning(record, checks)
        }
    };
    r.end()?;
    if let Some(outer) = outer {
        outer.end()?;
    }
    Ok((value, edges))
}

type Values = BTreeMap<ObjectId, Value>;
struct Pages<'a> {
    leaves: Vec<&'a Value>,
    ends: Vec<usize>,
    tree_ok: bool,
    lists_ok: bool,
}
impl Tree {
    fn pages<'a>(&self, values: &'a Values, cap: usize, work: &mut Allowance) -> Result<Pages<'a>> {
        let mut p = Pages {
            leaves: vec![],
            ends: vec![],
            tree_ok: self.empty == 0,
            lists_ok: true,
        };
        let Some((top, levels, total)) = self.top else {
            return Ok(p);
        };
        let mut entries = vec![(top, total)];
        p.tree_ok = total == self.count as u64;
        for _ in 0..levels {
            let mut next = vec![];
            let mut ends = vec![];
            for (id, n) in entries {
                let Value::List(list) = &values[&id] else {
                    return Err(TREE);
                };
                p.tree_ok &= !list.is_empty()
                    && n != 0
                    && list.iter().try_fold(0u64, |s, e| s.checked_add(e.1)) == Some(n);
                if next.len().saturating_add(list.len()) > cap {
                    return Err(Error::Limit);
                }
                work.copies::<(ObjectId, u64)>(list.len())?;
                next.extend_from_slice(list);
                ends.push(next.len());
            }
            p.tree_ok &= next.len() > 1;
            p.lists_ok &= ends
                == cuts(
                    &next
                        .iter()
                        .map(|(id, _)| id.as_bytes()[0])
                        .collect::<Vec<_>>(),
                    true,
                );
            entries = next;
        }
        let mut count = 0usize;
        for (id, n) in entries {
            let value = &values[&id];
            let k = match value {
                Value::Parameters(v) => v.len(),
                Value::Rows(v) => v.len(),
                Value::Gaps(v) => v.len(),
                _ => return Err(TREE),
            };
            count = count
                .checked_add(k)
                .filter(|&v| v <= cap)
                .ok_or(Error::Limit)?;
            p.tree_ok &= n != 0 && n == k as u64;
            p.ends.push(count);
            p.leaves.push(value);
        }
        p.tree_ok &= count == self.count;
        Ok(p)
    }
}

fn links(values: &Values, id: ObjectId) -> Result<&[WireLink]> {
    match &values[&id] {
        Value::Links(v) => Ok(v),
        _ => Err(Error::Kind),
    }
}
fn target(values: &Values, id: ObjectId) -> Result<ObjectId> {
    match values[&id] {
        Value::Component(id) => Ok(id),
        _ => Err(Error::Kind),
    }
}
impl WireLink {
    fn resolve(&self, r: &Region, shared: &[usize], exits: bool) -> Result<Link> {
        let i = usize::try_from(self.key >> 3).map_err(|_| LINK)?;
        let port = usize::try_from(self.port.unwrap_or(0)).map_err(|_| LINK)?;
        let kind = (self.key >> 1) & 3;
        let source = match kind {
            0 if port == 0 => Link::Parameter(i),
            1 if i > 0 => Link::Result(r.rows.len().checked_sub(i).ok_or(LINK)?, port),
            2 => Link::Result(*shared.get(i).ok_or(LINK)?, port),
            _ => return Err(LINK),
        };
        let actual = r.port(source, r.rows.len())?;
        if is_strict(actual) {
            return Err(STRICT);
        }
        if (exits && kind == 2) || self.schema != actual || self.port == Some(0) {
            return Err(LINK);
        }
        if let Link::Result(index, _) = source
            && !exits
            && kind == 1
            && shared.binary_search(&index).is_ok()
        {
            return Err(LINK);
        }
        Ok(source)
    }
}

impl Head {
    fn expand(&self, values: &Values, work: &mut Allowance) -> Result<Region> {
        let parameters = self.parameters.pages(values, PORTS, work)?;
        let rows = self.rows.pages(values, ROWS, work)?;
        let gaps = self.gaps.pages(values, ROWS, work)?;
        let mut region = Region {
            boundary: self.boundary.clone(),
            parameters: vec![],
            rows: vec![],
            exits: vec![],
        };
        for v in &parameters.leaves {
            let Value::Parameters(p) = v else {
                return Err(TREE);
            };
            for port in p {
                work.port(port)?;
            }
            region.parameters.extend_from_slice(p);
        }
        let mut packed: Vec<&Packed> = Vec::new();
        for v in &rows.leaves {
            let Value::Rows(page) = v else {
                return Err(TREE);
            };
            work.copies::<Row>(page.len())?;
            for row in page {
                work.take(row.attributes.len())?;
                for port in &row.results {
                    work.port(port)?;
                }
                work.copies::<Link>(links(values, row.inputs)?.len())?;
                let Value::Children(children) = &values[&row.children] else {
                    return Err(Error::Kind);
                };
                work.copies::<ObjectId>(children.len())?;
            }
            packed.extend(page);
        }
        let yields = boundary(&self.boundary)?;
        let strict = region.parameters.last().is_some_and(|p| is_strict(p));
        let exits = links(values, self.exits)?;
        if strict != yields.last().is_some_and(|p| is_strict(p)) {
            return Err(STRICT);
        }
        for row in &packed {
            if row.strict && !strict
                || row.strict != row.results.last().is_some_and(|p| is_strict(p))
            {
                return Err(STRICT);
            }
        }
        let mut shared = vec![];
        let mut gap_hashes = vec![];
        // Strict spelling precedes every link error across the whole region.
        // Keep scanning for explicit token references even after a bad gap or link.
        let mut bad_link = false;
        let mut previous = 0u64;
        'pages: for v in &gaps.leaves {
            let Value::Gaps(list) = v else {
                return Err(TREE);
            };
            for &n in list {
                previous = previous.saturating_add(n);
                if previous > packed.len() as u64 {
                    bad_link = true;
                    break 'pages;
                }
                bad_link |= n == 0;
                // A zero first gap has no target. Preserve its slot as out of range.
                shared.push((previous as usize).checked_sub(1).unwrap_or(packed.len()));
                gap_hashes.push(gap_hash(n));
            }
        }
        let mut resolve = |list: &[WireLink], r: &Region, exits| -> Result<Vec<Link>> {
            let mut out = Vec::with_capacity(list.len());
            for link in list {
                match link.resolve(r, &shared, exits) {
                    Ok(source) => out.push(source),
                    Err(LINK) => bad_link = true,
                    Err(e) => return Err(e),
                }
            }
            Ok(out)
        };
        let mut token = region
            .parameters
            .len()
            .checked_sub(1)
            .filter(|_| strict)
            .map(Link::Parameter);
        for (i, row) in packed.iter().enumerate() {
            let mut inputs = resolve(links(values, row.inputs)?, &region, false)?;
            if row.strict {
                inputs.push(token.ok_or(STRICT)?);
                token = Some(Link::Result(i, row.results.len() - 1));
            }
            let Value::Children(children) = &values[&row.children] else {
                return Err(Error::Kind);
            };
            region.rows.push(Row {
                meaning: target(values, row.operation)?,
                attributes: row.attributes.clone(),
                results: row.results.clone(),
                children: children
                    .iter()
                    .map(|&id| target(values, id))
                    .collect::<Result<_>>()?,
                inputs,
            });
        }
        region.exits = resolve(exits, &region, true)?;
        region.exits.extend(token);
        if bad_link || region.exits.len() != yields.len() || region.shared() != shared {
            return Err(LINK);
        }
        region.order()?;
        let cut = Error::Canonical("cut");
        if !parameters.lists_ok || parameters.ends != parameter_cuts(&region.parameters) {
            return Err(cut);
        }
        if !parameters.tree_ok {
            return Err(TREE);
        }
        if !rows.lists_ok
            || !gaps.lists_ok
            || gaps.ends != cuts(&gap_hashes, false)
            || rows.ends != row_cuts(packed.iter().copied())
        {
            return Err(cut);
        }
        if !rows.tree_ok || !gaps.tree_ok {
            return Err(TREE);
        }
        Ok(region)
    }
}

// Finish a complete object before opening its first reference. The second
// pass uses that same walk's postorder, including bodies of definitions.
impl Archive {
    fn walk(
        &self,
        work: &mut Allowance,
        root: ObjectId,
        codec: &impl Fn(&str, &[u8]) -> Result<()>,
    ) -> Result<(Values, Vec<ObjectId>)> {
        let mut pending = vec![((root, Kind::Region), false)];
        let mut values = Values::new();
        let mut seen = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        let mut finished = Vec::new();
        while let Some(((id, kind), done)) = pending.pop() {
            if done {
                visiting.remove(&id);
                finished.push(id);
                continue;
            }
            check_cycle(&visiting, id)?;
            if let Some(previous) = seen.get(&id) {
                if *previous != kind {
                    return Err(Error::Kind);
                }
                continue;
            }
            let (ty, bytes) = self.objects.get(&id).ok_or(Error::Missing)?;
            if ty.id_of(bytes) != id {
                return Err(Error::Object);
            }
            if *ty != kind.physical() {
                return Err(Error::Kind);
            }
            if bytes.len() > MAX_OBJECT {
                return Err(Error::Limit);
            }
            let (value, edges) = parse(work, kind, bytes, codec)?;
            seen.insert(id, kind);
            visiting.insert(id);
            values.insert(id, value);
            pending.push(((id, kind), true));
            pending.extend(edges.into_iter().rev().map(|edge| (edge, false)));
        }
        Ok((values, finished))
    }

    /// Re-encode a fixture for byte accounting only. This does not
    /// authorize its use or return any semantic identity.
    pub fn measure(
        &self,
        root: ObjectId,
        expansion_bytes: usize,
    ) -> Result<BTreeMap<ObjectId, (ObjectType, usize)>> {
        let mut work = Allowance(expansion_bytes);
        let (values, order) = self.walk(&mut work, root, &|kind, b| {
            if matches!(kind, "port" | "attributes" | "meaning" | "region_boundary") {
                fields(b)?;
            } else {
                fields(b.get(4..).ok_or(SHORT)?)?;
            }
            Ok(())
        })?;
        let mut out = Self::new();
        for id in order {
            let got = match &values[&id] {
                Value::Plain => out.put(ObjectType::BLOB, self.objects[&id].1.clone())?,
                Value::Meaning(m, deps) => {
                    let ids = deps
                        .iter()
                        .map(|&(c, _)| target(&values, c))
                        .collect::<Result<Vec<_>>>()?;
                    out.meaning(m, &ids)?
                }
                Value::Head(h) => {
                    let r = h.expand(&values, &mut work)?;
                    let Value::Summary(_, s) = &values[&h.summary] else {
                        return Err(Error::Kind);
                    };
                    out.pack(&r, *s)?
                }
                _ => continue,
            };
            if got != id {
                return Err(Error::Object);
            }
        }
        if out.objects.len() != values.len() {
            return Err(Error::Object);
        }
        Ok(out
            .objects
            .into_iter()
            .map(|(id, (k, b))| (id, (k, b.len())))
            .collect())
    }

    pub fn unpack(&self, root: ObjectId, uses: &mut Uses, codec: &impl Language) -> Result<Loaded> {
        self.checked(root, uses, codec)?
            .0
            .remove(&root)
            .ok_or(Error::Missing)
    }
    pub(super) fn checked(
        &self,
        root: ObjectId,
        uses: &mut Uses,
        codec: &impl Language,
    ) -> Result<(BTreeMap<ObjectId, Loaded>, BTreeSet<ObjectId>)> {
        let mut work = Allowance(codec.expansion_bytes());
        let (values, finished) = self.walk(&mut work, root, &|kind, b| codec.field(kind, b))?;
        let mut loaded = BTreeMap::<ObjectId, Loaded>::new();
        let mut meanings = BTreeMap::new();
        let mut depths = BTreeMap::new();
        for id in finished {
            match &values[&id] {
                Value::Meaning(record, dependencies) => {
                    for &(component, want) in dependencies {
                        let dep = target(&values, component)?;
                        let got = match &values[&dep] {
                            Value::Meaning(m, _) => blake3::derive_key("w1 air-se/3 meaning", m),
                            Value::Head(_) => *loaded[&dep].root.as_bytes(),
                            Value::Plain => *blake3::hash(&self.objects[&dep].1).as_bytes(),
                            _ => return Err(Error::Kind),
                        };
                        if got != want {
                            return Err(Error::Root);
                        }
                    }
                    meanings.insert(id, record.clone());
                }
                Value::Head(head) => {
                    let region = head.expand(&values, &mut work)?;
                    let depth = region
                        .rows
                        .iter()
                        .flat_map(|r| &r.children)
                        .map(|id| depths[id] + 1usize)
                        .max()
                        .unwrap_or(0);
                    if depth > 64 {
                        return Err(Error::Limit);
                    }
                    depths.insert(id, depth);
                    let (digest, summary) = codec.verify(&region, &meanings, &loaded)?;
                    let Value::Summary(channels, facts) = &values[&head.summary] else {
                        return Err(Error::Kind);
                    };
                    if *facts != summary || *channels != region.channels()? {
                        return Err(Error::Canonical("summary"));
                    }
                    let reverse = uses.rebuild(&region)?;
                    loaded.insert(
                        id,
                        Loaded {
                            root: digest,
                            region,
                            uses: reverse,
                            summary,
                        },
                    );
                }
                _ => (),
            }
        }
        Ok((loaded, values.into_keys().collect()))
    }
}

fn check_cycle(visiting: &BTreeSet<ObjectId>, id: ObjectId) -> Result<()> {
    if visiting.contains(&id) {
        return Err(Error::Cyclic);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_unfinished_object_is_a_cycle() {
        let mut open = BTreeSet::from([profile()]);
        assert_eq!(check_cycle(&open, profile()), Err(Error::Cyclic));
        open.remove(&profile());
        assert_eq!(check_cycle(&open, profile()), Ok(()));
    }
    fn strict_port() -> Data {
        let ty = [2u32.to_le_bytes().as_slice(), &tuple(&[&[0; 12]])].concat();
        tuple(&[&ty, &[0; 12], &[0; 12]])
    }
    #[test]
    fn strict_exit_targets() {
        let (_, mut r) = super::super::tests::chain(4, 0);
        let token = strict_port();
        r.parameters.push(token.clone());
        r.rows[3].results.push(token.clone());
        // Gap 4 maps shared slot 0 to the final row. Only port 1 is strict.
        let exit = |key, port, schema| WireLink { key, port, schema }.resolve(&r, &[3], true);
        assert_eq!(exit(11, Some(1), token.clone()), Err(STRICT));
        assert_eq!(exit(4, None, r.rows[3].results[0].clone()), Err(LINK));
        assert_eq!(exit(13, Some(1), token.clone()), Err(LINK)); // absent slot 1
        assert_eq!(exit(5, Some(1), token), Err(STRICT));
    }
    #[test]
    fn strict_operand_targets() {
        let (_, mut r) = super::super::tests::chain(1, 0);
        let token = strict_port();
        r.parameters.push(token.clone());
        r.rows[0].results.push(token.clone());
        let operand = |key, port, schema| WireLink { key, port, schema };
        let plain = &r.parameters[0];
        // Parameter 1, previous result 1, shared result 1.
        for (key, port, shared) in [(8, None, &[][..]), (11, Some(1), &[]), (5, Some(1), &[0])] {
            let link = operand(key, port, plain.clone());
            assert_eq!(link.resolve(&r, shared, false), Err(STRICT), "key {key}");
        }
        // A strict label on a plain parameter does not name the token.
        assert_eq!(operand(0, None, token).resolve(&r, &[], false), Err(LINK));
    }
    #[test]
    fn wrong_cut_with_fresh_ids() {
        let (mut a, r) = super::super::tests::chain(300, 8);
        let root = a.pack(&r, Summary::default()).unwrap();
        let (values, _) = a
            .walk(&mut Allowance(MAX_OBJECT), root, &|k, b| {
                AddFixture.field(k, b)
            })
            .unwrap();
        let Value::Head(head) = &values[&root] else {
            panic!()
        };
        let leaves = head
            .rows
            .pages(&values, ROWS, &mut Allowance(MAX_OBJECT))
            .unwrap();
        let mut lines = super::super::tests::EXAMPLES.lines().skip_while(|l| {
            !l.starts_with("refused record: the first page of rows ends one row too late:")
        });
        let target = lines
            .next()
            .unwrap()
            .split_once(": record ")
            .unwrap()
            .1
            .split_once(" answer ")
            .unwrap()
            .0;
        assert_eq!(
            lines.next().unwrap(),
            format!("  from record {}", root.to_hex())
        );
        let (original, changed) = lines
            .next()
            .unwrap()
            .strip_prefix("  change page ends: ")
            .unwrap()
            .split_once(" to ")
            .unwrap();
        let ends = |s: &str| {
            s.split_whitespace()
                .map(|v| v.parse::<usize>().unwrap())
                .collect::<Vec<_>>()
        };
        let changed = ends(changed);
        assert_eq!(leaves.ends, ends(original));
        assert_eq!(changed[0], leaves.ends[0] + 1);
        assert_eq!(changed[1..], leaves.ends[1..]);
        let mut rows = Vec::new();
        for leaf in leaves.leaves {
            let Value::Rows(p) = leaf else { panic!() };
            rows.extend_from_slice(p);
        }
        let mut list = Vec::new();
        count(&mut list, changed.len());
        let mut start = 0;
        for end in changed {
            let part = &rows[start..end];
            start = end;
            let id = a.put(ObjectType::AIR_ROWS, pack::rows(part)).unwrap();
            list.extend(id.as_bytes());
            count(&mut list, part.len());
        }
        let top = a.put(ObjectType::AIR_LIST, list).unwrap();
        let mut header = a.objects[&root].1.clone();
        let old = head.rows.top.unwrap().0;
        let at = header
            .windows(32)
            .position(|v| v == old.as_bytes())
            .unwrap();
        header[at..at + 32].copy_from_slice(top.as_bytes());
        let bad = a.put(ObjectType::AIR_REGION, header).unwrap();
        assert_eq!(bad.to_hex(), target);
        assert_eq!(
            a.unpack(bad, &mut Uses::default(), &AddFixture)
                .unwrap_err(),
            Error::Canonical("cut")
        );
    }
}
