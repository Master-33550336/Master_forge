use super::*;

impl Manifest {
    pub fn encode(&self) -> Result<Data> {
        let mut b = REV.to_vec();
        count(&mut b, self.parents.len());
        for p in &self.parents {
            b.extend(p.as_bytes());
        }
        number(&mut b, self.generation);
        b.extend(self.record.as_bytes());
        b.extend(self.root.as_bytes());
        b.extend(profile().as_bytes());
        b.extend(self.lock.as_bytes());
        b.push(u8::from(self.source.is_some()));
        if let Some(id) = self.source {
            b.extend(id.as_bytes());
        }
        count(&mut b, self.attachments.len());
        for (k, id) in &self.attachments {
            number(&mut b, *k);
            b.extend(id.as_bytes());
        }
        Self::parse(&b)?;
        Ok(b)
    }
}

// Keep the order of first use irrespective of the map's iteration order.
#[derive(Default)]
struct Dictionary<'a> {
    indices: BTreeMap<&'a [u8], usize>,
    data: Data,
}
impl<'a> Dictionary<'a> {
    fn index(&mut self, bytes: &'a [u8], sized: bool) -> usize {
        let n = self.indices.len();
        *self.indices.entry(bytes).or_insert_with(|| {
            if sized {
                blob(&mut self.data, bytes);
            } else {
                self.data.extend(bytes);
            }
            n
        })
    }
    fn write(self, out: &mut Data) {
        count(out, self.indices.len());
        out.extend(self.data);
    }
}
fn parameters(page: &[Data]) -> Result<Data> {
    let mut types = Dictionary::default();
    let mut entries = vec![];
    count(&mut entries, page.len());
    for p in page {
        let [ty, role, name] = fixed(p)?;
        count(&mut entries, types.index(ty, true));
        blob(&mut entries, role);
        blob(&mut entries, name);
    }
    let mut b = vec![];
    types.write(&mut b);
    b.extend(entries);
    Ok(b)
}
pub(super) fn rows(page: &[Packed]) -> Data {
    let mut dict: [Dictionary; 4] = Default::default();
    let mut entries = vec![];
    count(&mut entries, page.len());
    for r in page {
        count(
            &mut entries,
            2 * dict[0].index(r.operation.as_bytes(), false) + usize::from(r.strict),
        );
        count(&mut entries, r.results.len());
        for p in &r.results {
            count(&mut entries, dict[1].index(p, true));
        }
        blob(&mut entries, &r.attributes);
        option(&mut entries, r.instance);
        count(&mut entries, dict[2].index(r.children.as_bytes(), false));
        count(&mut entries, dict[3].index(r.inputs.as_bytes(), false));
    }
    let mut b = vec![];
    for d in dict {
        d.write(&mut b);
    }
    b.extend(entries);
    b
}

impl Default for Archive {
    fn default() -> Self {
        Self {
            objects: BTreeMap::from([(profile(), (ObjectType::BLOB, PROFILE.1.clone()))]),
        }
    }
}
impl Archive {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn objects(&self) -> impl Iterator<Item = (ObjectId, ObjectType, &[u8])> {
        self.objects
            .iter()
            .map(|(&id, (ty, b))| (id, *ty, b.as_slice()))
    }
    pub fn put(&mut self, ty: ObjectType, b: Data) -> Result<ObjectId> {
        if b.len() > MAX_OBJECT {
            return Err(Error::Limit);
        }
        let id = ty.id_of(&b);
        match self.objects.entry(id) {
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert((ty, b));
            }
            std::collections::btree_map::Entry::Occupied(e) => {
                if e.get() != &(ty, b) {
                    return Err(Error::Object);
                }
            }
        }
        Ok(id)
    }
    fn aux(&mut self, k: u8, payload: &[u8]) -> Result<ObjectId> {
        let mut b = vec![];
        blob(&mut b, AUX);
        b.extend(profile().as_bytes());
        b.push(k);
        blob(&mut b, payload);
        self.put(ObjectType::BLOB, b)
    }
    fn component(&mut self, k: u64, id: ObjectId) -> Result<ObjectId> {
        let mut b = vec![];
        number(&mut b, k);
        b.extend(id.as_bytes());
        self.aux(0, &b)
    }
    pub fn meaning(&mut self, bytes: &[u8], deps: &[ObjectId]) -> Result<ObjectId> {
        let m = fixed::<17>(bytes)?;
        let bindings = fields(m[16])?;
        let form = tag(m[6])?;
        if bindings.len() != deps.len() || form > 3 {
            return Err(Error::Canonical("meaning"));
        }
        let mut b = vec![];
        blob(&mut b, bytes);
        number(&mut b, form.into());
        count(&mut b, deps.len());
        for (binding, &id) in bindings.into_iter().zip(deps) {
            let [kind, _] = fixed(binding)?;
            let k = u64::from(tag(kind)?);
            if k > 2 {
                return Err(Error::Canonical("meaning"));
            }
            number(&mut b, k);
            b.extend(self.component(k, id)?.as_bytes());
        }
        self.put(ObjectType::AIR_MEANING, b)
    }
    fn tree(&mut self, head: &mut Data, mut leaves: Vec<(ObjectId, usize)>) -> Result<()> {
        count(head, leaves.iter().map(|x| x.1).sum());
        let mut level = 0;
        while leaves.len() > 1 {
            let mut next = vec![];
            let mut start = 0;
            let keys = leaves
                .iter()
                .map(|(id, _)| id.as_bytes()[0])
                .collect::<Vec<_>>();
            for end in cuts(&keys, true) {
                let mut b = vec![];
                count(&mut b, end - start);
                let mut total = 0;
                for &(id, n) in &leaves[start..end] {
                    b.extend(id.as_bytes());
                    count(&mut b, n);
                    total += n;
                }
                next.push((self.put(ObjectType::AIR_LIST, b)?, total));
                start = end;
            }
            leaves = next;
            level += 1;
        }
        count(head, level);
        if let Some((id, n)) = leaves.first() {
            head.extend(id.as_bytes());
            count(head, *n);
        }
        Ok(())
    }
    fn links(
        &mut self,
        r: &Region,
        links: &[Link],
        at: usize,
        shared: &[usize],
        exit: bool,
    ) -> Result<ObjectId> {
        let mut b = vec![];
        count(&mut b, links.len());
        for &link in links {
            let schema = r.port(link, at)?;
            if is_strict(schema) {
                return Err(STRICT);
            }
            let (key, p) = match link {
                Link::Parameter(i) => (8 * i, 0),
                Link::Result(i, p) => match shared.binary_search(&i) {
                    Ok(j) if !exit => (8 * j + 4, p),
                    _ => (8 * (at - i) + 2, p),
                },
            };
            count(&mut b, key + usize::from(p > 0));
            if p > 0 {
                count(&mut b, p);
            }
            blob(&mut b, schema);
        }
        self.aux(if exit { 3 } else { 2 }, &b)
    }

    /// Build a candidate. Publication requires an independent checked reload.
    pub fn pack(&mut self, r: &Region, summary: Summary) -> Result<ObjectId> {
        if r.parameters.len() > PORTS || r.rows.len() > ROWS || r.exits.len() > PORTS {
            return Err(Error::Limit);
        }
        let yields = boundary(&r.boundary)?;
        if yields.len() != r.exits.len() {
            return Err(LINK);
        }
        let strict = r.parameters.last().is_some_and(|p| is_strict(p));
        if strict != yields.last().is_some_and(|p| is_strict(p)) {
            return Err(STRICT);
        }
        for (i, row) in r.rows.iter().enumerate() {
            if row.results.len() > PORTS || row.children.len() > PORTS || row.inputs.len() > PORTS {
                return Err(Error::Limit);
            }
            for &input in &row.inputs {
                r.port(input, i)?;
            }
        }
        for &l in &r.exits {
            r.port(l, r.rows.len())?;
        }
        r.order()?;
        let shared = r.shared();
        let mut token = strict.then(|| Link::Parameter(r.parameters.len() - 1));
        let mut packed = Vec::new();
        for (i, row) in r.rows.iter().enumerate() {
            let compact = row.results.last().is_some_and(|p| is_strict(p));
            let mut links = row.inputs.as_slice();
            if compact {
                let (&last, rest) = links.split_last().ok_or(STRICT)?;
                if Some(last) != token {
                    return Err(STRICT);
                }
                links = rest;
                token = Some(Link::Result(i, row.results.len() - 1));
            }
            let mut kids = vec![];
            count(&mut kids, row.children.len());
            for &id in &row.children {
                kids.extend(self.component(1, id)?.as_bytes());
            }
            packed.push(Packed {
                operation: self.component(0, row.meaning)?,
                strict: compact,
                results: row.results.clone(),
                attributes: row.attributes.clone(),
                instance: instance(&row.attributes)?,
                children: self.aux(1, &kids)?,
                inputs: self.links(r, links, i, &shared, false)?,
            });
        }
        let mut head = HEADER.to_vec();
        head.extend(profile().as_bytes());
        blob(&mut head, &r.boundary);
        let mut leaves = vec![];
        let mut start = 0;
        for end in parameter_cuts(&r.parameters) {
            leaves.push((
                self.put(
                    ObjectType::AIR_PARAMETERS,
                    parameters(&r.parameters[start..end])?,
                )?,
                end - start,
            ));
            start = end;
        }
        self.tree(&mut head, leaves)?;
        let mut exits = r.exits.as_slice();
        if let Some(t) = token {
            let (&last, rest) = exits.split_last().ok_or(STRICT)?;
            if last != t {
                return Err(STRICT);
            }
            exits = rest;
        }
        head.extend(
            self.links(r, exits, r.rows.len(), &shared, true)?
                .as_bytes(),
        );
        let mut leaves = vec![];
        let mut start = 0;
        for end in row_cuts(packed.iter()) {
            leaves.push((
                self.put(ObjectType::AIR_ROWS, rows(&packed[start..end]))?,
                end - start,
            ));
            start = end;
        }
        self.tree(&mut head, leaves)?;
        let gaps: Vec<_> = shared
            .iter()
            .scan(0, |past, i| {
                let step = i + 1 - *past;
                *past = i + 1;
                Some(step)
            })
            .collect();
        let mut leaves = vec![];
        let mut start = 0;
        for end in cuts(
            &gaps.iter().map(|&g| gap_hash(g as u64)).collect::<Vec<_>>(),
            false,
        ) {
            let mut b = vec![];
            for &gap in &gaps[start..end] {
                count(&mut b, gap);
            }
            leaves.push((self.put(ObjectType::AIR_GAPS, b)?, end - start));
            start = end;
        }
        self.tree(&mut head, leaves)?;
        let mut info = vec![];
        let channels = r.channels()?;
        count(&mut info, channels.len());
        for c in channels {
            blob(&mut info, &c);
        }
        info.extend([
            u8::from(summary.can_stop),
            u8::from(summary.nondeterministic),
        ]);
        head.extend(self.aux(6, &info)?.as_bytes());
        self.put(ObjectType::AIR_REGION, head)
    }
}
