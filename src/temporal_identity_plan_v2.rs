//! Compiler-host proof planning only. Typed producer must authenticate dense,
//! immutable affine loan identities, fixed object/type/range and complete edges.
//! Distinct loan IDs have independent release rights. Unknown, suspension and
//! exceptional edges invalidate all facts; STOP preserves only admitted loans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Read(u8),
    Write(u8),
    AcquireR(u8),
    AcquireW(u8),
    Release(u8),
    Pure,
    Unknown,
    Suspend,
    Stop,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Normal,
    Exception,
}
#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub to: usize,
    pub kind: Kind,
}
#[derive(Clone, Debug)]
pub struct Node {
    pub op: Op,
    pub edges: Vec<Edge>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    pub facts: Option<u16>,
    pub omit: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Input,
    Nonconvergent,
}
fn id(op: Op) -> Option<u8> {
    match op {
        Op::Read(i) | Op::Write(i) | Op::AcquireR(i) | Op::AcquireW(i) | Op::Release(i) => Some(i),
        _ => None,
    }
}
fn transfer(m: u16, op: Op) -> u16 {
    if matches!(op, Op::Unknown | Op::Suspend) {
        return 0;
    }
    let Some(i) = id(op) else { return m };
    let shift = 2 * i;
    let old = (m >> shift) & 3;
    let next = match op {
        Op::Release(_) => 0,
        Op::AcquireR(_) => 1,
        Op::Read(_) => old | 1,
        _ => 3,
    };
    (m & !(3 << shift)) | (next << shift)
}
pub fn temporal_identity_plan_v2(count: u8, nodes: &[Node]) -> Result<Vec<Decision>, Error> {
    let n = nodes.len();
    if count == 0 || count > 8 || n == 0 || n > 64 {
        return Err(Error::Input);
    }
    for v in nodes {
        if id(v.op).is_some_and(|i| i >= count) || v.edges.len() > 2 * n {
            return Err(Error::Input);
        }
        let mut seen = 0u128;
        for e in &v.edges {
            if e.to >= n {
                return Err(Error::Input);
            }
            let key = 2 * e.to + usize::from(e.kind == Kind::Exception);
            if seen & (1u128 << key) != 0 {
                return Err(Error::Input);
            }
            seen |= 1u128 << key;
        }
    }
    let mut facts = vec![None; n];
    facts[0] = Some(0u16);
    let mut queued = 1u64;
    let mut queue = vec![0usize];
    let mut cursor = 0;
    while cursor < queue.len() {
        let p = queue[cursor];
        cursor += 1;
        queued &= !(1u64 << p);
        let normal = transfer(facts[p].ok_or(Error::Nonconvergent)?, nodes[p].op);
        for e in &nodes[p].edges {
            let v = e.to;
            let out = if e.kind == Kind::Exception { 0 } else { normal };
            let next = facts[v].map_or(out, |m| m & out);
            if facts[v] != Some(next) {
                facts[v] = Some(next);
                if queued & (1u64 << v) == 0 {
                    queued |= 1u64 << v;
                    queue.push(v);
                }
            }
        }
        if queue.len() > (2 * usize::from(count) + 1) * n + 1 {
            return Err(Error::Nonconvergent);
        }
    }
    Ok(facts
        .into_iter()
        .zip(nodes)
        .map(|(m, v)| Decision {
            facts: m,
            omit: m.is_some_and(|f| match v.op {
                Op::Read(i) => f & (1 << (2 * i)) != 0,
                Op::Write(i) => f & (2 << (2 * i)) != 0,
                _ => false,
            }),
        })
        .collect())
}
#[cfg(test)]
mod tests {
    use super::*;
    use Kind::*;
    use Op::*;
    fn e(to: usize, kind: Kind) -> Edge {
        Edge { to, kind }
    }
    fn n(op: Op, edges: &[Edge]) -> Node {
        Node {
            op,
            edges: edges.to_vec(),
        }
    }
    #[test]
    fn controls() {
        let a = temporal_identity_plan_v2(
            2,
            &[
                n(AcquireW(0), &[e(1, Normal)]),
                n(AcquireR(1), &[e(2, Normal)]),
                n(Release(0), &[e(3, Normal)]),
                n(Read(1), &[e(4, Normal)]),
                n(Write(0), &[]),
            ],
        )
        .unwrap();
        assert!(a[3].omit && !a[4].omit);
        let b = temporal_identity_plan_v2(
            2,
            &[
                n(AcquireW(0), &[e(1, Normal), e(2, Exception)]),
                n(Read(0), &[e(3, Normal)]),
                n(Pure, &[e(3, Normal)]),
                n(Write(0), &[]),
            ],
        )
        .unwrap();
        assert!(b[1].omit && !b[3].omit);
        let c = temporal_identity_plan_v2(
            2,
            &[
                n(AcquireW(0), &[e(1, Normal)]),
                n(Read(0), &[e(2, Normal), e(2, Exception)]),
                n(Read(0), &[e(1, Normal)]),
            ],
        )
        .unwrap();
        // The checked read at node 2 re-establishes read authority on its normal edge.
        assert!(c[1].omit && !c[2].omit);
        let lost = temporal_identity_plan_v2(
            2,
            &[
                n(AcquireW(0), &[e(1, Normal)]),
                n(Read(0), &[e(2, Normal), e(2, Exception)]),
                n(Pure, &[e(1, Normal)]),
            ],
        )
        .unwrap();
        assert!(!lost[1].omit);
        let d = temporal_identity_plan_v2(
            8,
            &[
                n(AcquireW(7), &[e(1, Normal)]),
                n(Read(7), &[]),
                n(Write(7), &[]),
            ],
        )
        .unwrap();
        assert_eq!(d[1].facts, Some(49152));
        assert!(d[1].omit && d[2].facts.is_none());
        assert_eq!(
            temporal_identity_plan_v2(0, &[n(Pure, &[])]),
            Err(Error::Input)
        );
        assert_eq!(
            temporal_identity_plan_v2(9, &[n(Pure, &[])]),
            Err(Error::Input)
        );
        assert_eq!(temporal_identity_plan_v2(2, &[]), Err(Error::Input));
        assert_eq!(
            temporal_identity_plan_v2(2, &[n(Read(2), &[])]),
            Err(Error::Input)
        );
        assert_eq!(
            temporal_identity_plan_v2(2, &[n(Pure, &[e(1, Normal)])]),
            Err(Error::Input)
        );
        assert_eq!(
            temporal_identity_plan_v2(2, &[n(Pure, &[e(0, Normal), e(0, Normal)])]),
            Err(Error::Input)
        );
    }
    #[test]
    fn exhaustive_two_identity_oracle() {
        const OPS: [Op; 14] = [
            Pure,
            Unknown,
            Suspend,
            Stop,
            Read(0),
            Read(1),
            Write(0),
            Write(1),
            AcquireR(0),
            AcquireR(1),
            AcquireW(0),
            AcquireW(1),
            Release(0),
            Release(1),
        ];
        let (mut graphs, mut states, mut checks, mut omitted, mut retained, mut exception_edges) =
            (0, 0, 0, 0, 0, 0);
        for bits in 0u16..256 {
            let mut nodes: Vec<Node> = (0..2)
                .map(|i| {
                    n(
                        Pure,
                        &(0..2)
                            .flat_map(|j| {
                                [Normal, Exception].into_iter().enumerate().filter_map(
                                    move |(k, kind)| {
                                        if bits & (1 << (4 * i + 2 * j + k)) != 0 {
                                            Some(e(j, kind))
                                        } else {
                                            None
                                        }
                                    },
                                )
                            })
                            .collect::<Vec<_>>(),
                    )
                })
                .collect();
            for a in OPS {
                for b in OPS {
                    nodes[0].op = a;
                    nodes[1].op = b;
                    let decisions = temporal_identity_plan_v2(2, &nodes).unwrap();
                    graphs += 1;
                    let mut q: Vec<usize> = (0..9).collect();
                    let mut seen = (1u32 << 9) - 1;
                    let mut k = 0;
                    while k < q.len() {
                        let v = q[k] / 9;
                        let state = q[k] % 9;
                        k += 1;
                        states += 1;
                        let op = nodes[v].op;
                        let lane = id(op).unwrap_or(0) as usize;
                        let power = if lane == 0 { 1 } else { 3 };
                        let loan = (state / power) % 3;
                        if matches!(op, Read(_) | Write(_)) {
                            checks += 1;
                            if decisions[v].omit {
                                omitted += 1;
                                assert!(match op {
                                    Read(_) => loan > 0,
                                    Write(_) => loan == 2,
                                    _ => false,
                                })
                            } else {
                                retained += 1
                            }
                        }
                        let normal = match op {
                            Read(_) if loan == 0 => 0,
                            Write(_) if loan != 2 => 0,
                            AcquireR(_) | AcquireW(_) if loan != 0 => 0,
                            AcquireR(_) => 1u16 << (state + power),
                            AcquireW(_) => 1u16 << (state + 2 * power),
                            Release(_) => 1u16 << (state - loan * power),
                            Unknown | Suspend => 511,
                            _ => 1u16 << state,
                        };
                        for edge in &nodes[v].edges {
                            let values = if edge.kind == Exception {
                                exception_edges += 1;
                                511
                            } else {
                                normal
                            };
                            for s in 0..9 {
                                if values & (1 << s) != 0 {
                                    let z = edge.to * 9 + s;
                                    if seen & (1u32 << z) == 0 {
                                        seen |= 1u32 << z;
                                        q.push(z);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(
            (graphs, states, checks, omitted, retained, exception_edges),
            (50176, 768384, 218880, 1344, 217536, 779328)
        );
        println!(
            "TEMPORAL_IDENTITY_V2_PASS graphs={graphs} states={states} checks={checks} omitted={omitted} retained={retained} exceptionEdges={exception_edges}"
        );
    }
}
