//! Local-boundary scenarios use the production checks without registering
//! new operations. Complete exchanges go through the byte reader.
use super::*;
use claims::registration::exchange_with;

fn pin() -> Pin {
    Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap()
}

pub(super) fn missing(m: &[u8], reader: &mut ProofReader) -> Result<()> {
    let (bytes, _) = exchange_for(m, false, false);
    let mut exchange = inspect(&bytes)?;
    let body = digest(arg(field(m, 13), 0));
    assert!(exchange.entries.remove(&(Tag::Region, body)).is_some());
    match reader.read_regions(&exchange.encode(), &[pin()], &Approvals::default()) {
        Err(ProofError::Format { error, .. }) => Err(error),
        _ => panic!("missing body must stop before checking a definition"),
    }
}

fn repeat(m: &[u8], expr: &str) -> Vec<u8> {
    let sig = field(m, 4);
    let one = arg(field(field(sig, 2), 0), 0);
    let result = sum(2, &[one, &encoded(expr)]);
    change(m, 4, &change(sig, 2, &tuple(&[&result])))
}

pub(super) fn cache_earlier(c: &Case, all: &Cases) -> Result<()> {
    let subject = &all[c["subject"]];
    assert_eq!((c["cache"], c["change"]), ("verified", "missing body link"));
    let m = repeat(reshape(), subject["repeat"]);
    let count = subject["body_data"].parse().unwrap();
    let folder = std::env::temp_dir().join(format!("mf-earlier-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let mut reader = ProofReader::default();
    reader.set_cache(Some(&folder));
    for _ in 0..2 {
        assert_eq!(
            answer(claims::checked_definition(&m, Some(count), &mut reader)),
            subject["expected"]
        );
    }
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    let result = missing(&m, &mut reader);
    std::fs::remove_dir_all(folder).unwrap();
    result
}

pub(super) fn body(c: &Case) -> Result<()> {
    let sig = field(reshape(), 4);
    let one = field(field(sig, 2), 0);
    let results = array(c["signature"])
        .into_iter()
        .map(|v| {
            assert_eq!(v, "data");
            one
        })
        .collect::<Vec<_>>();
    let mut m = change(reshape(), 4, &change(sig, 2, &tuple(&results)));
    let yields = array(c["yields"]);
    if c["bad"] == "missing digest" {
        return missing(&m, &mut ProofReader::default());
    }
    if c["bad"] == "dependencies" {
        return claims::checked_definition(
            &change(&m, 16, &tuple(&[])),
            Some(yields.len()),
            &mut ProofReader::default(),
        )
        .map(drop);
    }
    assert_eq!(c["bad"], "body row");
    // The body uses output 1 of a parameter with only output 0.
    let zero = 0u64.to_le_bytes();
    let p = port(&[]);
    let param = Record::parameter(0, &p)?;
    let port = Projection::default().port(&p)?;
    let input = tuple(&[&unit(1), param.digest(), &1u64.to_le_bytes()]);
    let sqrt = meaning("core.scalar/sqrt@1").unwrap();
    let node = Record::encode(
        Tag::Node,
        &[
            sqrt.digest(),
            &tuple(&[&port]),
            &tuple(&[&zero, &unit(0)]),
            &zero,
            &tuple(&[&input]),
        ],
    )?;
    let output = tuple(&[&unit(2), node.digest(), &zero]);
    let ys = yields
        .iter()
        .map(|v| {
            assert_eq!(*v, "data");
            tuple(&[&port, &output])
        })
        .collect::<Vec<_>>();
    let obs = list(&vec![unit(0); ys.len()]);
    let region = Record::encode(
        Tag::Region,
        &[
            &tuple(&[&port]),
            &tuple(&[&zero, &zero]),
            &zero,
            &zero,
            &zero,
            &tuple(&[&obs, &zero]),
            &list(&ys),
        ],
    )?;
    m = change(&m, 13, &sum(2, &[region.digest()]));
    m = change(&m, 16, &tuple(&[&tuple(&[&unit(1), region.digest()])]));
    let (bytes, _) = exchange_with(&m, false, false, &[param, node, region], None);
    read_regions(&bytes, &[pin()], &Approvals::default()).map(drop)
}

pub(super) fn open_use(c: &Case) -> Result<()> {
    let zero = 0u64.to_le_bytes();
    // This step-one row supplies no base or formal shape. A fixed input
    // keeps the independent count check separate from arbitrary rank.
    let mut m = repeat(&stride(2, 1), c["repeat"]);
    let sig = change(field(&m, 4), 3, &tuple(&[&sum(3, &[&zero])]));
    let source = sum(1, &[&zero]);
    m = change(&m, 4, &change(&sig, 4, &tuple(&[&tuple(&[&source])])));
    m = change(&m, 5, &tuple(&[&unit(0)]));
    let emit = registry::test_instruction(
        "emit",
        &format!(
            "some({}) [view(0, list(list(digit), [list(digit, [digit(int(0), int(1))])]))]",
            arg_text(c["emit_count"])
        ),
    );
    m = rule(&m, &[sum(2, &[&unit(3)]), emit]);
    assert_eq!(c["body_data"], "1");
    let setting = sum(3, &[&sum(0, &[&zero])]);
    let attr = tuple(&[&tuple(&[&option(Some(&setting))]), &unit(0)]);
    let (bytes, offset) = exchange_with(&m, false, false, &[], Some(&attr));
    let err = read_regions(&bytes, &[pin()], &Approvals::default()).unwrap_err();
    assert_eq!(err.offset, offset, "{err:?}");
    Err(err)
}

// The visit meter and a renamed key operation's direct rights are local
// inputs. No v1 operation can inject the meter into a registered exchange.
pub(super) fn ordered(c: &Case, all: &Cases) -> Result<()> {
    let ids = array(c["order"]);
    let view = (ids[0] == "first-view").then(|| bad_view(&all[ids[0]]));
    let visits = all["first-row"]["rule_visits"].parse().unwrap();
    let rights = (ids[1] == "first-rights").then(|| &all[ids[1]]);
    let mut site = "first-view";
    let result = (|| {
        if let Some(m) = view {
            claims::definition(&m)?;
        }
        site = "first-row";
        table::test_visits(visits)?;
        if let Some(r) = rights {
            site = "first-rights";
            local(r)?;
        }
        Ok(())
    })();
    assert_eq!(site, ids[0]);
    result
}
