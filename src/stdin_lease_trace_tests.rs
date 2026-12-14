//! Bounded executable differential: actual native host implementation vs
//! finite owner-lane transition model. No OS or concurrent scheduler claim.
use crate::stdin_lease_host::{Error, Kind, Lease, Physical, Read, StdinLeaseHost};
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Terminal { Open, Eof, Failed, Revoked }
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Mode { Read, Stream }
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Model {
    consumer: Option<Mode>, demand: bool, in_flight: bool, staged: Option<u8>,
    terminal: Terminal, lease_issued: bool, ticket_issued: bool,
}
#[derive(Clone, Copy, Debug)]
enum Act { Claim(Mode), Request, Poll, Start, Empty, Data, Eof, Failure, Cancel, Revoke }
const ACTIONS: [Act; 11] = [Act::Claim(Mode::Read), Act::Claim(Mode::Stream), Act::Request,
    Act::Poll, Act::Start, Act::Empty, Act::Data, Act::Eof, Act::Failure, Act::Cancel, Act::Revoke];
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Outcome { Ok, Pending, Empty, Data, Eof, Busy, ReadBusy, StaleLease, StalePhysical, Revoked, Failed, Cancelled, Noop, Ticket }
impl Model {
    fn initial() -> Self { Self { consumer: None, demand: false, in_flight: false, staged: None,
        terminal: Terminal::Open, lease_issued: false, ticket_issued: false } }
    fn delivery(&mut self) -> Outcome {
        let outcome = if let Some(n)=self.staged.take() {
            if n==0 { Outcome::Empty } else { Outcome::Data }
        } else { match self.terminal {
            Terminal::Eof => Outcome::Eof, Terminal::Failed => Outcome::Failed, _ => return Outcome::Pending,
        }};
        self.demand=false;
        if self.consumer==Some(Mode::Read)||matches!(outcome,Outcome::Eof|Outcome::Failed) { self.consumer=None; }
        outcome
    }
    fn step(&mut self, act: Act) -> Outcome {
        match act {
            Act::Claim(mode) => {
                if self.terminal==Terminal::Revoked { return Outcome::Revoked; }
                if self.consumer.is_some() { return Outcome::Busy; }
                self.consumer=Some(mode);self.lease_issued=true;Outcome::Ok
            }
            Act::Request|Act::Poll => {
                if !self.lease_issued { return Outcome::Noop; }
                if self.consumer.is_none() { return Outcome::StaleLease; }
                if matches!(act,Act::Request) {
                    if self.demand { return Outcome::ReadBusy; } self.demand=true;
                } else if !self.demand { return Outcome::ReadBusy; }
                self.delivery()
            }
            Act::Start => {
                if self.terminal!=Terminal::Open||!self.demand||self.in_flight||self.staged.is_some() { return Outcome::Pending; }
                self.in_flight=true;self.ticket_issued=true;Outcome::Ticket
            }
            Act::Empty|Act::Data|Act::Eof|Act::Failure => {
                if !self.ticket_issued { return Outcome::Noop; }
                if !self.in_flight { return Outcome::StalePhysical; }
                self.in_flight=false;
                if self.terminal!=Terminal::Revoked {
                    match act {
                        Act::Empty => self.staged=Some(0), Act::Data => self.staged=Some(1),
                        Act::Eof => self.terminal=Terminal::Eof, Act::Failure => self.terminal=Terminal::Failed,
                        _ => unreachable!(),
                    }
                }
                Outcome::Ok
            }
            Act::Cancel => {
                if self.consumer.take().is_some() { self.demand=false;Outcome::Cancelled } else { Outcome::Noop }
            }
            Act::Revoke => {
                self.consumer=None;self.demand=false;self.staged=None;self.terminal=Terminal::Revoked;Outcome::Ok
            }
        }
    }
}
fn err(e: Error) -> Outcome {
    match e {
        Error::ConsumerBusy=>Outcome::Busy, Error::ReadBusy=>Outcome::ReadBusy, Error::StaleLease=>Outcome::StaleLease,
        Error::StalePhysical=>Outcome::StalePhysical, Error::Revoked=>Outcome::Revoked, Error::SourceFailure=>Outcome::Failed,
        _=>panic!("unexpected error {e:?}"),
    }
}
fn read(r: Result<Read,Error>) -> Outcome {
    match r {
        Ok(Read::Pending)=>Outcome::Pending, Ok(Read::Eof)=>Outcome::Eof,
        Ok(Read::Record(s)) if s.is_empty()=>Outcome::Empty,
        Ok(Read::Record(s)) if &*s=="x"=>Outcome::Data,
        Ok(Read::Record(s))=>panic!("wrong record {s:?}"), Err(e)=>err(e),
    }
}
fn actual_step(q: &mut StdinLeaseHost, lease: &mut Option<Lease>, ticket: &mut Option<Physical>, act: Act) -> Outcome {
    match act {
        Act::Claim(mode)=>match q.claim(if mode==Mode::Read {Kind::Read}else{Kind::Stream}) {
            Ok(l)=>{*lease=Some(l);Outcome::Ok},Err(e)=>err(e),
        },
        Act::Request=>lease.map_or(Outcome::Noop,|l|read(q.request(l))),
        Act::Poll=>lease.map_or(Outcome::Noop,|l|read(q.poll(l))),
        Act::Start=>match q.start(){Ok(Some(p))=>{*ticket=Some(p);Outcome::Ticket},Ok(None)=>Outcome::Pending,Err(e)=>err(e)},
        Act::Empty|Act::Data|Act::Eof|Act::Failure=>ticket.map_or(Outcome::Noop,|p|{
            let input=match act {Act::Empty=>Ok(Some(&b""[..])),Act::Data=>Ok(Some(&b"x"[..])),Act::Eof=>Ok(None),_=>Err(())};
            q.complete(p,input).map_or_else(err,|_|Outcome::Ok)
        }),
        Act::Cancel=>if lease.is_some_and(|l|q.cancel(l)){Outcome::Cancelled}else{Outcome::Noop},
        Act::Revoke=>{q.revoke();Outcome::Ok},
    }
}
fn replay(trace: &[Act]) -> Model {
    let mut m=Model::initial();let mut q=StdinLeaseHost::new(4).unwrap();
    let mut l=None;let mut p=None;
    for a in trace {
        let expect=m.step(*a);let observed=actual_step(&mut q,&mut l,&mut p,*a);
        assert_eq!(expect,observed,"trace {trace:?}, step {a:?}");
        let c=q.accounting();
        assert_eq!((c.lease,c.pending,c.physical,c.staged,c.staged_bytes,q.quiescent()),
            (m.consumer.is_some(),m.demand,m.in_flight,m.staged.is_some(),usize::from(m.staged.unwrap_or(0)),
             m.terminal==Terminal::Revoked&&!m.in_flight),"state trace {trace:?}");
    }
    m
}
#[test]
fn exhaustive_reachable_owner_lane_projection() {
    let initial=Model::initial();let mut seen=HashSet::from([initial]);let mut todo=VecDeque::from([(initial,Vec::new())]);
    let mut edges=0;let mut outcomes=HashSet::new();
    while let Some((state,trace))=todo.pop_front() {
        for a in ACTIONS {
            let mut expected=state;let outcome=expected.step(a);
            outcomes.insert(format!("{outcome:?}"));
            let mut next=trace.clone();next.push(a);
            assert_eq!(replay(&next),expected);
            edges+=1;
            if seen.insert(expected){todo.push_back((expected,next));}
        }
    }
    assert!(seen.len()>20&&edges==seen.len()*ACTIONS.len());
    for witness in ["Empty","Data","Eof","Failed","StalePhysical","StaleLease","Revoked","Cancelled","Ticket"] {
        assert!(outcomes.contains(witness),"missing witness {witness}");
    }
    println!("PASS actual native stdin refinement: {} projected states, {} edges, {} outcomes",seen.len(),edges,outcomes.len());
}
