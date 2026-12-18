//! A selector must survive history paging without acquiring any authority from its label.
use super::*;
use crate::review::PathKey;
use witty_core::git::Commit;

struct Selected<'a>(&'a Publication);

impl Selections for Selected<'_> {
    fn oid(&self, id: &Oid) -> Result<String, Failure> {
        self.0
            .contains(id)
            .then(|| id.to_string())
            .ok_or(Failure::Invalid)
    }

    fn path(&self, key: PathKey) -> Result<Vec<u8>, Failure> {
        self.0
            .lookup(key)
            .map(<[u8]>::to_vec)
            .ok_or(Failure::Invalid)
    }
}

#[test]
fn trace_ignores_display_text_and_republishes_the_original_path_and_parents() {
    let mut first = Publication::new(7);
    let target = first.oid(&"1".repeat(40));
    let bytes = b"file\n\xff";
    let mut path = first.path(bytes);
    path.label = WireText::cut("different");
    let q = Request::trace(target.clone(), path, true);
    let walk = core::Walk::default();
    let request = q.resolve(&Selected(&first), &walk).unwrap();
    assert_eq!(request.filter.path.as_deref(), Some(bytes.as_slice()));
    assert!(request.filter.follow);
    let commit = Commit {
        oid: "2".repeat(40),
        parents: vec!["3".repeat(40)],
        author: String::new(),
        date: String::new(),
        subject: String::new(),
        refs: String::new(),
    };
    let mut next = Publication::new(8);
    let result = Page::publish(
        &core::Page {
            at: request.at,
            filter: request.filter,
            commits: vec![commit.clone()],
            ..core::Page::default()
        },
        &mut next,
    );
    assert!(next.contains(&target));
    assert!(next.contains(&commit.oid));
    assert!(next.contains(&commit.parents[0]));
    assert_eq!(q.resolve(&Selected(&next), &walk), Err(Failure::Invalid));
    let resolved = result.request.resolve(&Selected(&next), &walk).unwrap();
    assert_eq!(resolved.filter.path.as_deref(), Some(bytes.as_slice()));
    let displayed = result.request.filter.path.unwrap();
    assert_eq!(displayed.key.request, 8);
    assert_ne!(displayed.label.as_str(), "different");
}

#[test]
fn requests_refuse_unpublished_tips_invalid_filters_and_overflowing_offsets() {
    let available = Publication::new(1);
    let walk = core::Walk::default();
    let mut q = Request::branch(WireText::cut("a".repeat(64)));
    assert_eq!(
        q.resolve(&Selected(&available), &walk),
        Err(Failure::Invalid)
    );
    q.at = None;
    q.offset = core::MAX_RESULTS;
    assert_eq!(
        q.resolve(&Selected(&available), &walk),
        Err(Failure::Invalid)
    );
    q.offset = 0;
    q.filter.object = WireText::cut("HEAD~1");
    assert_eq!(
        q.resolve(&Selected(&available), &walk),
        Err(Failure::Invalid)
    );
    assert_eq!(
        Request::first()
            .resolve(&Selected(&available), &walk)
            .unwrap()
            .offset,
        0
    );
}

#[test]
fn oversized_search_terms_and_layout_lists_fail_during_decode() {
    let packet = |len| {
        postcard::to_stdvec(&(
            "m".repeat(len),
            "",
            "",
            "",
            "",
            "",
            None::<NamedPath>,
            false,
        ))
        .unwrap()
    };
    assert!(postcard::from_bytes::<Filter>(&packet(MAX_TERM)).is_ok());
    assert!(postcard::from_bytes::<Filter>(&packet(MAX_TERM + 1)).is_err());
    let oversized = vec![Lane::default(); MAX_COMMITS + 1];
    let packet = postcard::to_stdvec(&(oversized, 0_u8, false, false)).unwrap();
    assert!(postcard::from_bytes::<Graph>(&packet).is_err());
}

#[test]
fn the_largest_page_and_graph_round_trip_inside_the_server_frame() {
    let oid = Oid::cut("f".repeat(64));
    let commit = GitCommit {
        oid: oid.clone(),
        parents: WireVec::cut(vec![oid.clone(); 32]),
        author: WireText::cut("a".repeat(512)),
        date: WireText::cut("d".repeat(64)),
        subject: WireText::cut("s".repeat(1024)),
        refs: WireText::cut("r".repeat(2048)),
    };
    let lane = Lane {
        column: u8::MAX,
        color: u8::MAX,
        incoming: WireVec::cut(vec![u8::MAX; MAX_LANES]),
        outgoing: WireVec::cut(vec![(u8::MAX, u8::MAX, u8::MAX); 2 * MAX_LANES]),
    };
    let filter = Filter {
        author: WireText::cut("a".repeat(MAX_TERM)),
        message: WireText::cut("m".repeat(MAX_TERM)),
        since: WireText::cut("1999-01-01"),
        until: WireText::cut("2999-01-01"),
        object: oid.clone(),
        literal: WireText::cut("t".repeat(MAX_PATH)),
        path: Some(NamedPath {
            key: PathKey {
                request: u64::MAX,
                index: u32::MAX,
            },
            label: WireText::cut("p".repeat(16384)),
        }),
        follow: true,
    };
    let page = Page {
        request: Request {
            offset: u32::MAX,
            at: Some(oid),
            filter: Box::new(filter),
        },
        commits: WireVec::cut(vec![commit; MAX_COMMITS]),
        graph: Graph {
            lanes: WireVec::cut(vec![lane; MAX_COMMITS]),
            width: u8::MAX,
            overflow: true,
            shallow: true,
        },
        more_commits: true,
        moved: true,
        incomplete: true,
    };
    let bytes = postcard::to_stdvec(&page).unwrap();
    assert!(bytes.len() + 1024 < crate::MAX_SERVER_FRAME);
    assert_eq!(postcard::from_bytes::<Page>(&bytes).unwrap(), page);
    let mut s = Snapshot::default();
    s.walk.layout(
        None,
        0,
        core::Frontier::default(),
        &[Commit {
            oid: "a".repeat(40),
            parents: Vec::new(),
            author: String::new(),
            date: String::new(),
            subject: String::new(),
            refs: String::new(),
        }],
    );
    assert_eq!(Graph::initial(&s).lanes.len(), 1);
}
