#[path="../src/stdin_byte_framer.rs"] mod stdin_byte_framer;
#[path="../src/stdin_lease_host.rs"] mod stdin_lease_host;
#[path="../src/stdin_descriptor_broker.rs"] mod stdin_descriptor_broker;
use stdin_descriptor_broker::{StdinDescriptorBroker as B,Drive,Chunk};
use stdin_lease_host::{Kind,Read,Error};
fn ticket(d:Drive)->Chunk{match d{Drive::ReadChunk(t)=>t,_=>panic!("expected chunk")}}
#[test]
fn cancelled_partial_input_and_tail_replay(){
    let bytes="😀\r\n\nlast".as_bytes();
    for cut in 1..6 {
        let mut b=B::new(8,16).unwrap();let a=b.claim(Kind::Stream).unwrap();
        assert_eq!(b.request(a),Ok(Read::Pending));let t=ticket(b.drive().unwrap());
        assert_eq!(b.drive(),Ok(Drive::Idle));assert!(b.cancel(a));
        let mut prefix=bytes[..cut].to_vec();b.complete_chunk(t,Ok(Some(&prefix))).unwrap();prefix.fill(99);
        assert_eq!(b.drive(),Ok(Drive::Idle));assert_eq!(b.retained_bytes(),cut);
        let s=b.claim(Kind::Stream).unwrap();assert_eq!(b.request(s),Ok(Read::Pending));
        let u=ticket(b.drive().unwrap());assert_ne!(u,t);
        assert_eq!(b.complete_chunk(t,Ok(Some(b"bad\n"))),Err(Error::StalePhysical));
        b.complete_chunk(u,Ok(Some(&bytes[cut..]))).unwrap();
        assert_eq!(b.drive(),Ok(Drive::Published));assert_eq!(b.poll(a),Err(Error::StaleLease));
        assert_eq!(b.poll(s),Ok(Read::Record("😀".into())));
        assert_eq!(b.request(s),Ok(Read::Pending));assert_eq!(b.drive(),Ok(Drive::Published));
        assert_eq!(b.poll(s),Ok(Read::Record("".into())));
        assert_eq!(b.request(s),Ok(Read::Pending));let v=ticket(b.drive().unwrap());
        b.complete_chunk(v,Ok(None)).unwrap();assert_eq!(b.drive(),Ok(Drive::Published));
        assert_eq!(b.poll(s),Ok(Read::Record("last".into())));
        assert_eq!(b.request(s),Ok(Read::Pending));assert_eq!(b.drive(),Ok(Drive::Published));
        assert_eq!(b.poll(s),Ok(Read::Eof));b.revoke().unwrap();assert!(b.quiescent());assert_eq!(b.retained_bytes(),0);
    }
}
#[test]
fn revoke_and_cross_descriptor(){
    let mut x=B::new(8,4).unwrap();let mut y=B::new(8,4).unwrap();
    let a=x.claim(Kind::Read).unwrap();let b=y.claim(Kind::Read).unwrap();
    x.request(a).unwrap();y.request(b).unwrap();let p=ticket(x.drive().unwrap());let q=ticket(y.drive().unwrap());
    assert_ne!(p,q);assert_eq!(x.complete_chunk(q,Ok(Some(b"x\n"))),Err(Error::StalePhysical));
    x.revoke().unwrap();assert!(!x.quiescent());x.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();assert!(x.quiescent());
    y.complete_chunk(q,Ok(Some(b"12345"))).unwrap();assert_eq!(y.poll(b),Err(Error::SourceFailure));
    y.revoke().unwrap();assert!(y.quiescent());
    let mut z=B::new(8,8).unwrap();let a=z.claim(Kind::Read).unwrap();z.request(a).unwrap();
    let p=ticket(z.drive().unwrap());z.complete_chunk(p,Ok(Some(b"a"))).unwrap();
    z.revoke().unwrap();assert!(z.quiescent());assert_eq!(z.retained_bytes(),0);
}
#[test]
fn sticky_failures(){
    for (bytes,error) in [(&b"\xff\nsecret"[..],Error::InvalidRecord),(&b""[..],Error::SourceFailure),(&b"abcdefghi"[..],Error::SourceFailure)]{
        let mut b=B::new(8,8).unwrap();let a=b.claim(Kind::Read).unwrap();
        b.request(a).unwrap();let t=ticket(b.drive().unwrap());b.complete_chunk(t,Ok(Some(bytes))).unwrap();
        if error==Error::InvalidRecord{assert_eq!(b.drive(),Ok(Drive::Published));}
        assert_eq!(b.retained_bytes(),0);assert_eq!(b.poll(a),Err(error));let s=b.claim(Kind::Read).unwrap();assert_eq!(b.request(s),Err(error));
        assert_eq!(b.drive(),Ok(Drive::Idle));b.revoke().unwrap();assert!(b.quiescent());
    }
}

#[cfg(unix)]
#[test]
fn actual_broker_pipe_cancelled_first_read(){
    use std::io::Read as _;
    use std::process::{Command,Stdio};
    let mut child=Command::new("sh").args(["-c","printf '\\360\\237\\230\\200\\r\\n\\nx\\r'"]).stdout(Stdio::piped()).spawn().unwrap();
    let mut pipe=child.stdout.take().unwrap();
    let mut broker=B::new(8,2).unwrap();
    let old=broker.claim(Kind::Read).unwrap();
    assert_eq!(broker.request(old),Ok(Read::Pending));
    let first=ticket(broker.drive().unwrap());
    assert!(broker.cancel(old));
    let active=broker.claim(Kind::Stream).unwrap();
    assert_eq!(broker.request(active),Ok(Read::Pending));
    assert_eq!(broker.drive(),Ok(Drive::Idle));
    let mut buf=[0u8;2];
    let n=pipe.read(&mut buf).unwrap();assert!(n>0);
    broker.complete_chunk(first,Ok(Some(&buf[..n]))).unwrap();
    let expected=["😀","","x\r"];let mut seen=0;
    for _ in 0..32 {
        match broker.drive().unwrap(){
            Drive::ReadChunk(t)=>{let n=pipe.read(&mut buf).unwrap();broker.complete_chunk(t,Ok(if n==0{None}else{Some(&buf[..n])})).unwrap();}
            Drive::Published=>match broker.poll(active).unwrap(){
                Read::Eof=>{assert_eq!(seen,expected.len());broker.revoke().unwrap();assert!(broker.quiescent());assert!(child.wait().unwrap().success());return;}
                Read::Record(record)=>{assert_eq!(&*record,expected[seen]);seen+=1;assert_eq!(broker.request(active),Ok(Read::Pending));}
                Read::Pending=>panic!("published pending"),
            },
            Drive::Idle=>panic!("unexpected idle"),
        }
    }
    panic!("pipe did not finish");
}

#[test]
fn continuation_gate_completion_retirement_and_abandonment(){
    use stdin_descriptor_broker::{StdinReadContinuation as Gate,BeginRead,ResumeRead};
    fn suspended(g:&mut Gate)->stdin_lease_host::Lease{
        match g.begin().unwrap(){BeginRead::Suspended(l)=>l,_=>panic!("expected pending read")}
    }
    for retire_first in [false,true]{
        let mut g=Gate::new(8,8).unwrap();let l=suspended(&mut g);
        let p=ticket(g.drive().unwrap());
        assert_eq!(g.begin(),Err(Error::ReadBusy));
        if retire_first{assert!(g.retire(l));assert_eq!(g.dispatch(l),ResumeRead::Waiting);}
        g.complete_chunk(p,Ok(Some(b"a\nb\n"))).unwrap();
        assert_eq!(g.drive(),Ok(Drive::Published));
        if !retire_first{assert_eq!(g.dispatch(l),ResumeRead::Waiting);assert!(g.retire(l));}
        assert_eq!(g.dispatch(l),ResumeRead::Ready(Ok(Read::Record("a".into()))));
        assert_eq!(g.dispatch(l),ResumeRead::Stale);assert!(!g.retire(l));
        let next=suspended(&mut g);assert_eq!(g.drive(),Ok(Drive::Published));
        assert!(g.retire(next));assert_eq!(g.dispatch(l),ResumeRead::Stale);
        assert_eq!(g.dispatch(next),ResumeRead::Ready(Ok(Read::Record("b".into()))));
        let eof=suspended(&mut g);let t=ticket(g.drive().unwrap());assert!(g.retire(eof));
        g.complete_chunk(t,Ok(None)).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
        assert_eq!(g.dispatch(eof),ResumeRead::Ready(Ok(Read::Eof)));
        assert_eq!(g.begin(),Ok(BeginRead::Immediate(Read::Eof)));
    }
    for published in [false,true]{
        let mut g=Gate::new(8,8).unwrap();let old=suspended(&mut g);let p=ticket(g.drive().unwrap());
        if published{g.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));}
        assert!(g.abandon(old));assert_eq!(g.dispatch(old),ResumeRead::Stale);
        assert_eq!(g.begin(),Err(Error::ReadBusy));assert!(g.retire(old));
        if published{assert_eq!(g.begin(),Ok(BeginRead::Immediate(Read::Record("x".into()))));}
        else {
            let next=suspended(&mut g);assert_eq!(g.drive(),Ok(Drive::Idle));
            g.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
            assert!(g.retire(next));assert_eq!(g.dispatch(next),ResumeRead::Ready(Ok(Read::Record("x".into()))));
        }
    }
    let mut g=Gate::new(8,8).unwrap();let l=suspended(&mut g);let p=ticket(g.drive().unwrap());
    g.revoke().unwrap();assert!(!g.quiescent());assert_eq!(g.dispatch(l),ResumeRead::Stale);
    assert!(g.retire(l));assert!(!g.quiescent());
    g.complete_chunk(p,Ok(Some(b"late"))).unwrap();assert!(g.quiescent());assert_eq!(g.begin(),Err(Error::Revoked));
}

#[test]
fn level_wake_token_terminal_and_abandon(){
    use stdin_descriptor_broker::{StdinReadContinuation as Gate,BeginRead,ResumeRead};
    for retire_first in [false,true]{
        for outcome in [Ok(Some(&b"x\n"[..])),Ok(None),Err(()),Ok(Some(&b"\xff\n"[..]))]{
            let mut g=Gate::new(8,8).unwrap();
            let BeginRead::Suspended(l)=g.begin().unwrap() else{panic!("pending")};
            let p=ticket(g.drive().unwrap());assert_eq!(g.wake_token(),None);
            if retire_first{assert!(g.retire(l));assert_eq!(g.wake_token(),None);}
            g.complete_chunk(p,outcome).unwrap();
            if outcome.is_ok(){assert_eq!(g.wake_token(),None);assert_eq!(g.drive(),Ok(Drive::Published));}
            if !retire_first{assert_eq!(g.wake_token(),None);assert!(g.retire(l));}
            assert_eq!(g.wake_token(),Some(l));assert_eq!(g.wake_token(),Some(l));
            assert_eq!(g.complete_chunk(p,Ok(None)),Err(Error::StalePhysical));
            assert_eq!(g.wake_token(),Some(l));
            let expected=match outcome{Ok(Some(b"x\n"))=>Ok(Read::Record("x".into())),Ok(None)=>Ok(Read::Eof),Err(())=>Err(Error::SourceFailure),_=>Err(Error::InvalidRecord)};
            assert_eq!(g.dispatch(l),ResumeRead::Ready(expected));
            assert_eq!(g.wake_token(),None);assert_eq!(g.dispatch(l),ResumeRead::Stale);
        }
    }
    let mut g=Gate::new(8,8).unwrap();
    let BeginRead::Suspended(l)=g.begin().unwrap() else{panic!("pending")};
    let p=ticket(g.drive().unwrap());assert!(g.retire(l));
    g.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
    assert_eq!(g.wake_token(),Some(l));assert!(g.abandon(l));assert_eq!(g.wake_token(),None);
    assert_eq!(g.begin(),Ok(BeginRead::Immediate(Read::Record("x".into()))));
}

#[test]
fn exhausted_physical_identity_is_terminal_and_wakes_pending_read(){
    use stdin_descriptor_broker::{StdinReadContinuation as Gate,BeginRead,ResumeRead};
    let mut first=Gate::new(8,8).unwrap();let mut second=Gate::new(8,8).unwrap();
    let mut buffered=B::new(8,8).unwrap();
    let old=buffered.claim(Kind::Read).unwrap();assert_eq!(buffered.request(old),Ok(Read::Pending));
    let p=ticket(buffered.drive().unwrap());
    buffered.complete_chunk(p,Ok(Some(b"a\nsecret"))).unwrap();
    assert_eq!(buffered.drive(),Ok(Drive::Published));
    assert_eq!(buffered.poll(old),Ok(Read::Record("a".into())));assert_eq!(buffered.retained_bytes(),6);
    let l=buffered.claim(Kind::Read).unwrap();assert_eq!(buffered.request(l),Ok(Read::Pending));
    let BeginRead::Suspended(a)=first.begin().unwrap() else{panic!("pending")};
    let BeginRead::Suspended(b)=second.begin().unwrap() else{panic!("pending")};
    assert!(first.retire(a));
    stdin_lease_host::with_exhausted_ids_for_test(||{
        assert_eq!(first.drive(),Ok(Drive::Published));assert_eq!(first.wake_token(),Some(a));
        assert_eq!(first.dispatch(a),ResumeRead::Ready(Err(Error::IdentityExhausted)));
        assert_eq!(first.dispatch(a),ResumeRead::Stale);assert_eq!(first.begin(),Err(Error::IdentityExhausted));
        assert_eq!(second.drive(),Ok(Drive::Published));assert_eq!(second.wake_token(),None);
        assert!(second.retire(b));assert_eq!(second.wake_token(),Some(b));
        assert_eq!(second.dispatch(b),ResumeRead::Ready(Err(Error::IdentityExhausted)));
        assert_eq!(buffered.drive(),Ok(Drive::Published));assert_eq!(buffered.retained_bytes(),0);
        assert!(buffered.ready(l));assert_eq!(buffered.poll(l),Err(Error::IdentityExhausted));
    });
    // The test's independent allocator is restored; the descriptor's failure
    // is sticky even if fresh lease IDs are available.
    assert_eq!(first.begin(),Err(Error::IdentityExhausted));
    assert_eq!(second.begin(),Err(Error::IdentityExhausted));
    first.revoke().unwrap();second.revoke().unwrap();buffered.revoke().unwrap();
    assert!(first.quiescent()&&second.quiescent()&&buffered.quiescent());
    println!("PASS physical identity exhaustion, exact wake, retained-tail purge");
}

#[test]
fn queued_wake_revocation_and_successor_authority(){
    use stdin_descriptor_broker::{StdinReadContinuation as Gate,BeginRead,ResumeRead};
    for outcome in [Ok(Some(&b"x\n"[..])),Ok(None),Err(())]{
        let mut g=Gate::new(8,8).unwrap();
        let BeginRead::Suspended(a)=g.begin().unwrap() else{panic!("pending")};
        let p=ticket(g.drive().unwrap());assert!(g.retire(a));
        g.complete_chunk(p,outcome).unwrap();
        if outcome.is_ok(){assert_eq!(g.drive(),Ok(Drive::Published));}
        let queued=g.wake_token().unwrap();assert_eq!(queued,a);
        g.revoke().unwrap();assert!(g.quiescent());assert_eq!(g.wake_token(),None);
        assert_eq!(g.dispatch(queued),ResumeRead::Stale);assert!(!g.retire(queued));
        assert_eq!(g.begin(),Err(Error::Revoked));
    }
    let mut g=Gate::new(8,8).unwrap();
    let BeginRead::Suspended(a)=g.begin().unwrap() else{panic!("pending")};
    let p=ticket(g.drive().unwrap());assert!(g.retire(a));
    g.complete_chunk(p,Ok(Some(b"a\nb\n"))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
    let queued=g.wake_token().unwrap();assert_eq!(queued,a);
    assert_eq!(g.dispatch(queued),ResumeRead::Ready(Ok(Read::Record("a".into()))));
    let BeginRead::Suspended(b)=g.begin().unwrap() else{panic!("pending")};
    assert_eq!(g.drive(),Ok(Drive::Published));assert!(g.retire(b));
    assert_eq!(g.dispatch(queued),ResumeRead::Stale);assert!(!g.retire(queued));
    assert_eq!(g.wake_token(),Some(b));
    assert_eq!(g.dispatch(b),ResumeRead::Ready(Ok(Read::Record("b".into()))));
    g.revoke().unwrap();assert!(g.quiescent());
}

#[test]
fn stream_demand_identity_and_successor(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,StreamOp,ResumeRead};
    fn pending(g:&mut G,l:stdin_lease_host::Lease)->StreamOp{match g.next(l).unwrap(){StreamNext::Suspended(o)=>o,_=>panic!("pending")}}
    let mut g=G::new(8,16).unwrap();let s=g.open().unwrap();let a=pending(&mut g,s);
    let p=ticket(g.drive().unwrap());assert_eq!(g.next(s),Err(Error::ReadBusy));
    g.complete_chunk(p,Ok(Some(b"a\nb\nc\n"))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
    assert_eq!(g.wake_token(),None);assert!(g.retire(a));assert_eq!(g.wake_token(),Some(a));
    assert_eq!(g.dispatch(a),ResumeRead::Ready(Ok(Read::Record("a".into()))));
    let b=pending(&mut g,s);assert_ne!(a,b);assert!(!g.retire(a));assert_eq!(g.dispatch(a),ResumeRead::Stale);
    assert!(g.retire(b));assert_eq!(g.drive(),Ok(Drive::Published));assert_eq!(g.wake_token(),Some(b));
    assert_eq!(g.dispatch(a),ResumeRead::Stale);assert_eq!(g.dispatch(b),ResumeRead::Ready(Ok(Read::Record("b".into()))));
    let c=pending(&mut g,s);assert_eq!(g.drive(),Ok(Drive::Published));assert!(g.close(s));
    assert_eq!(g.open(),Err(Error::ReadBusy));assert_eq!(g.dispatch(c),ResumeRead::Stale);assert!(g.retire(c));
    let successor=g.open().unwrap();assert_ne!(s,successor);assert_eq!(g.next(s),Err(Error::StaleLease));
    assert_eq!(g.next(successor),Ok(StreamNext::Immediate(Read::Record("c".into()))));
    let d=pending(&mut g,successor);let q=ticket(g.drive().unwrap());assert!(g.close(successor));assert!(g.retire(d));
    let third=g.open().unwrap();let e=pending(&mut g,third);assert!(g.retire(e));assert_eq!(g.drive(),Ok(Drive::Idle));
    g.complete_chunk(q,Ok(None)).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));assert_eq!(g.dispatch(e),ResumeRead::Ready(Ok(Read::Eof)));
    assert_eq!(g.next(third),Err(Error::StaleLease));
    let fourth=g.open().unwrap();assert_eq!(g.next(fourth),Ok(StreamNext::Immediate(Read::Eof)));g.revoke().unwrap();assert!(g.quiescent());
}
#[test]
fn stream_revoke_waits_for_both_retirements(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,ResumeRead};
    for first in [false,true]{
        let mut g=G::new(8,8).unwrap();let s=g.open().unwrap();let StreamNext::Suspended(op)=g.next(s).unwrap()else{panic!("pending")};
        let p=ticket(g.drive().unwrap());g.revoke().unwrap();assert_eq!(g.dispatch(op),ResumeRead::Stale);
        if first{assert!(g.retire(op));assert!(!g.quiescent());}
        g.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();
        if !first{assert!(!g.quiescent());assert!(g.retire(op));}
        assert!(g.quiescent());assert_eq!(g.open(),Err(Error::Revoked));
    }
}

#[test]
fn stream_demand_cancellation(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,StreamOp,ResumeRead};
    fn pending(g:&mut G,l:stdin_lease_host::Lease)->StreamOp{
        match g.next(l).unwrap(){StreamNext::Suspended(op)=>op,_=>panic!("pending")}
    }
    for order in 0..3{for outcome in 0..4{
        let mut g=G::new(8,16).unwrap();let mut other=G::new(8,8).unwrap();
        let l=g.open().unwrap();let op=pending(&mut g,l);let p=ticket(g.drive().unwrap());
        let foreign=other.open().unwrap();let foreign_op=pending(&mut other,foreign);
        assert!(!g.abandon(foreign_op));
        let bytes=match outcome{0=>Ok(Some(&b"x\ny\n"[..])),1=>Ok(None),2=>Err(()),_=>Ok(Some(&b"\xff\n"[..]))};
        if order!=0{
            g.complete_chunk(p,bytes).unwrap();if outcome!=2{assert_eq!(g.drive(),Ok(Drive::Published));}
        }
        if order==2{assert!(g.retire(op));assert_eq!(g.wake_token(),Some(op));}
        assert!(g.abandon(op));assert!(!g.abandon(op));assert_eq!(g.wake_token(),None);
        assert_eq!(g.dispatch(op),ResumeRead::Stale);
        if order!=2{assert_eq!(g.next(l),Err(Error::ReadBusy));assert!(g.retire(op));}
        assert_eq!(g.open(),Err(Error::ConsumerBusy));
        if order==0{assert_eq!(g.drive(),Ok(Drive::Idle));g.complete_chunk(p,bytes).unwrap();}
        let r=match g.next(l){
            Ok(StreamNext::Immediate(r))=>Ok(r),
            Ok(StreamNext::Suspended(n))=>{
                assert_ne!(n,op);assert!(g.retire(n));assert_eq!(g.drive(),Ok(Drive::Published));
                assert_eq!(g.wake_token(),Some(n));assert!(!g.abandon(op));
                let ResumeRead::Ready(r)=g.dispatch(n) else{panic!("ready")};assert!(!g.abandon(n));r
            }
            Err(e)=>Err(e),
        };
        assert_eq!(r,match outcome{0=>Ok(Read::Record("x".into())),1=>Ok(Read::Eof),2=>Err(Error::SourceFailure),_=>Err(Error::InvalidRecord)});
        if outcome==0{let n=pending(&mut g,l);assert!(g.retire(n));assert_eq!(g.drive(),Ok(Drive::Published));
            assert_eq!(g.dispatch(n),ResumeRead::Ready(Ok(Read::Record("y".into()))));assert!(g.close(l));}
        else{assert_eq!(g.next(l),Err(Error::StaleLease));}
        assert_eq!(g.complete_chunk(p,Ok(Some(b"bad\n"))),Err(Error::StalePhysical));
        g.revoke().unwrap();assert!(g.quiescent());other.revoke().unwrap();assert!(other.retire(foreign_op)&&other.quiescent());
    }}
    for revoke in [false,true]{
        let mut g=G::new(8,8).unwrap();let l=g.open().unwrap();let op=pending(&mut g,l);let p=ticket(g.drive().unwrap());
        assert!(g.abandon(op));if revoke{g.revoke().unwrap();}else{assert!(g.close(l));}
        assert!(!g.quiescent());assert_eq!(g.open(),Err(Error::ReadBusy));assert!(g.retire(op));
        g.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();
        if !revoke{let l=g.open().unwrap();let n=pending(&mut g,l);assert!(g.retire(n));assert_eq!(g.drive(),Ok(Drive::Published));
            assert_eq!(g.dispatch(n),ResumeRead::Ready(Ok(Read::Record("x".into()))));g.revoke().unwrap();}
        assert!(g.quiescent());
    }
}

#[test]
fn held_stream_selection(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,ResumeRead};
    for outcome in 0..4{
        let mut g=G::new(8,16).unwrap();let l=g.open().unwrap();
        let a=g.reserve_next(l).unwrap();let p=ticket(g.drive().unwrap());
        let bytes=match outcome{0=>Ok(Some(&b"x\ny\n"[..])),1=>Ok(None),2=>Err(()),_=>Ok(Some(&b"\xff\n"[..]))};
        g.complete_chunk(p,bytes).unwrap();if outcome!=2{assert_eq!(g.drive(),Ok(Drive::Published));}
        assert!(g.retire(a));assert_eq!(g.wake_token(),Some(a));assert!(g.abandon(a));
        let b=g.reserve_next(l).unwrap();assert_ne!(a,b);assert_eq!(g.wake_token(),None);
        assert_eq!(g.dispatch(b),ResumeRead::Waiting);assert_eq!(g.drive(),Ok(Drive::Idle));
        assert_eq!(g.next(l),Err(Error::ReadBusy));assert_eq!(g.reserve_next(l),Err(Error::ReadBusy));
        assert!(g.retire(b));assert_eq!(g.wake_token(),Some(b));assert!(g.abandon(b));
        assert_eq!(g.dispatch(b),ResumeRead::Stale);
        let c=g.reserve_next(l).unwrap();assert_ne!(b,c);assert!(!g.abandon(a)&&!g.retire(b)&&g.retire(c));
        assert_eq!(g.wake_token(),Some(c));assert_eq!(g.dispatch(b),ResumeRead::Stale);
        assert_eq!(g.dispatch(c),ResumeRead::Ready(match outcome{0=>Ok(Read::Record("x".into())),1=>Ok(Read::Eof),2=>Err(Error::SourceFailure),_=>Err(Error::InvalidRecord)}));
        assert_eq!(g.dispatch(c),ResumeRead::Stale);
        if outcome==0{
            let StreamNext::Suspended(d)=g.next(l).unwrap() else{panic!("pending")};
            assert!(g.retire(d));assert_eq!(g.drive(),Ok(Drive::Published));
            assert_eq!(g.dispatch(d),ResumeRead::Ready(Ok(Read::Record("y".into()))));assert!(g.close(l));
        }else{assert_eq!(g.reserve_next(l),Err(Error::StaleLease));}
        g.revoke().unwrap();assert!(g.quiescent());
    }
}

#[test]
fn held_select_two_descriptor_loser_retirement(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,ResumeRead};
    for outcome in 0..4 { for retire_first in [false,true] {
        let mut winner=G::new(8,16).unwrap();
        let mut loser=G::new(8,16).unwrap();
        let wl=winner.open().unwrap();let ll=loser.open().unwrap();
        let w=winner.reserve_next(wl).unwrap();let old=loser.reserve_next(ll).unwrap();
        let wp=ticket(winner.drive().unwrap());let lp=ticket(loser.drive().unwrap());
        assert_eq!(loser.complete_chunk(wp,Ok(None)),Err(Error::StalePhysical));
        assert_eq!(winner.dispatch(old),ResumeRead::Stale);
        assert!(winner.retire(w));
        winner.complete_chunk(wp,Ok(Some(b"winner\n"))).unwrap();
        assert_eq!(winner.drive(),Ok(Drive::Published));
        assert_eq!(winner.dispatch(w),ResumeRead::Ready(Ok(Read::Record("winner".into()))));
        assert!(loser.abandon(old));assert_eq!(loser.dispatch(old),ResumeRead::Stale);
        assert_eq!(loser.reserve_next(ll),Err(Error::ReadBusy));
        let bytes=match outcome{0=>Ok(Some(&b"x\n"[..])),1=>Ok(None),2=>Err(()),_=>Ok(Some(&b"\xff\n"[..]))};
        let next=if retire_first {
            assert!(loser.retire(old));
            let n=loser.reserve_next(ll).unwrap();
            assert_eq!(loser.drive(),Ok(Drive::Idle));
            loser.complete_chunk(lp,bytes).unwrap();n
        }else{
            loser.complete_chunk(lp,bytes).unwrap();
            assert_eq!(loser.drive(),Ok(Drive::Idle));
            assert_eq!(loser.reserve_next(ll),Err(Error::ReadBusy));
            assert!(loser.retire(old));loser.reserve_next(ll).unwrap()
        };
        assert_ne!(next,old);assert_eq!(loser.wake_token(),None);
        assert_eq!(loser.dispatch(next),ResumeRead::Waiting);
        assert!(!loser.retire(old)&&!loser.abandon(old));
        if outcome!=2{assert_eq!(loser.drive(),Ok(Drive::Published));}
        assert!(loser.retire(next));assert_eq!(loser.wake_token(),Some(next));
        assert_eq!(loser.dispatch(next),ResumeRead::Ready(match outcome{0=>Ok(Read::Record("x".into())),1=>Ok(Read::Eof),2=>Err(Error::SourceFailure),_=>Err(Error::InvalidRecord)}));
        assert_eq!(loser.dispatch(next),ResumeRead::Stale);
        assert_eq!(loser.complete_chunk(lp,Ok(None)),Err(Error::StalePhysical));
        winner.revoke().unwrap();loser.revoke().unwrap();assert!(winner.quiescent()&&loser.quiescent());
    }}
    for carrier_first in [false,true] {
        let mut g=G::new(8,8).unwrap();let l=g.open().unwrap();
        let op=g.reserve_next(l).unwrap();let p=ticket(g.drive().unwrap());
        g.revoke().unwrap();assert_eq!(g.dispatch(op),ResumeRead::Stale);assert!(!g.quiescent());
        if carrier_first{assert!(g.retire(op));assert!(!g.quiescent());}
        g.complete_chunk(p,Ok(Some(b"late\n"))).unwrap();
        if !carrier_first{assert!(!g.quiescent());assert!(g.retire(op));}
        assert!(g.quiescent());assert_eq!(g.open(),Err(Error::Revoked));
    }
}

#[test]
fn pair_selection_commit(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,ResumeRead};
    for reverse in [false,true]{for loser_retired in [false,true]{for outcome in 0..4{
        let mut a=G::new(8,16).unwrap();let mut b=G::new(8,16).unwrap();
        let al=a.open().unwrap();let bl=b.open().unwrap();
        let ao=a.reserve_next(al).unwrap();let bo=b.reserve_next(bl).unwrap();
        let (w,wt,l,lt,ll)=if reverse{(&mut b,bo,&mut a,ao,al)}else{(&mut a,ao,&mut b,bo,bl)};
        let wp=ticket(w.drive().unwrap());let lp=ticket(l.drive().unwrap());
        assert_eq!(G::commit_pair(w,wt,l,lt),ResumeRead::Waiting);
        w.complete_chunk(wp,Ok(Some(b"win\n"))).unwrap();assert_eq!(w.drive(),Ok(Drive::Published));
        let bytes=match outcome{0=>Ok(Some(&b"lose\n"[..])),1=>Ok(None),2=>Err(()),_=>Ok(Some(&b"\xff\n"[..]))};
        l.complete_chunk(lp,bytes).unwrap();if outcome!=2{assert_eq!(l.drive(),Ok(Drive::Published));}
        assert_eq!(G::commit_pair(w,wt,l,lt),ResumeRead::Waiting);
        assert!(w.retire(wt));if loser_retired{assert!(l.retire(lt));}
        assert_eq!(G::commit_pair(w,wt,l,wt),ResumeRead::Stale);assert_eq!(w.wake_token(),Some(wt));
        assert_eq!(G::commit_pair(w,wt,l,lt),ResumeRead::Ready(Ok(Read::Record("win".into()))));
        assert_eq!(G::commit_pair(w,wt,l,lt),ResumeRead::Stale);
        assert_eq!(l.dispatch(lt),ResumeRead::Stale);
        if !loser_retired{assert_eq!(l.reserve_next(ll),Err(Error::ReadBusy));assert!(l.retire(lt));}
        let n=l.reserve_next(ll).unwrap();assert_ne!(n,lt);assert!(l.retire(n));assert_eq!(l.wake_token(),Some(n));
        assert_eq!(l.dispatch(n),ResumeRead::Ready(match outcome{0=>Ok(Read::Record("lose".into())),1=>Ok(Read::Eof),2=>Err(Error::SourceFailure),_=>Err(Error::InvalidRecord)}));
        w.revoke().unwrap();l.revoke().unwrap();assert!(w.quiescent()&&l.quiescent());
    }}}
    let mut a=G::new(8,8).unwrap();let mut b=G::new(8,8).unwrap();
    let al=a.open().unwrap();let bl=b.open().unwrap();let ao=a.reserve_next(al).unwrap();
    let StreamNext::Suspended(bo)=b.next(bl).unwrap() else{panic!("pending")};
    let p=ticket(a.drive().unwrap());a.complete_chunk(p,Ok(Some(b"x\n"))).unwrap();assert_eq!(a.drive(),Ok(Drive::Published));assert!(a.retire(ao));
    assert_eq!(G::commit_pair(&mut a,ao,&mut b,bo),ResumeRead::Stale);assert_eq!(a.wake_token(),Some(ao));
    assert!(b.abandon(bo)&&b.retire(bo));let fresh=b.reserve_next(bl).unwrap();
    assert_eq!(G::commit_pair(&mut a,ao,&mut b,bo),ResumeRead::Stale);
    assert_eq!(G::commit_pair(&mut a,ao,&mut b,fresh),ResumeRead::Ready(Ok(Read::Record("x".into()))));
    assert!(b.retire(fresh));a.revoke().unwrap();b.revoke().unwrap();assert!(a.quiescent()&&b.quiescent());
}

#[test]
fn shared_descriptor_gate(){
    use stdin_descriptor_broker::{StdinStreamContinuation as G,StreamNext,ResumeRead};
    for retire_first in [false,true]{
        let mut g=G::new(8,16).unwrap();let a=g.begin_read().unwrap();
        assert_eq!(g.open(),Err(Error::ReadBusy));assert_eq!(g.begin_read(),Err(Error::ReadBusy));
        let physical=ticket(g.drive().unwrap());
        if retire_first{assert!(g.retire(a));}
        assert!(g.abandon(a));assert_eq!(g.dispatch(a),ResumeRead::Stale);
        if !retire_first{assert_eq!(g.open(),Err(Error::ReadBusy));assert!(g.retire(a));}
        let s=g.open().unwrap();assert_eq!(g.begin_read(),Err(Error::ConsumerBusy));
        let b=g.reserve_next(s).unwrap();assert_ne!(b,a);
        assert_eq!(g.drive(),Ok(Drive::Idle));assert!(!g.retire(a));
        g.complete_chunk(physical,Ok(Some(b"a\nb\nc\n"))).unwrap();
        assert_eq!(g.drive(),Ok(Drive::Published));assert!(g.retire(b));
        assert_eq!(g.dispatch(b),ResumeRead::Ready(Ok(Read::Record("a".into()))));
        assert_eq!(g.begin_read(),Err(Error::ConsumerBusy));assert!(g.close(s));
        let c=g.begin_read().unwrap();assert!(g.retire(c));assert_eq!(g.drive(),Ok(Drive::Published));
        assert_eq!(g.dispatch(c),ResumeRead::Ready(Ok(Read::Record("b".into()))));
        let t=g.open().unwrap();let StreamNext::Suspended(d)=g.next(t).unwrap() else{panic!("pending")};
        assert!(g.retire(d));assert_eq!(g.drive(),Ok(Drive::Published));
        assert_eq!(g.dispatch(d),ResumeRead::Ready(Ok(Read::Record("c".into()))));assert!(g.close(t));
        let e=g.reserve_read().unwrap();assert!(g.retire(e));
        let q=ticket(g.drive().unwrap());g.complete_chunk(q,Ok(None)).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
        assert_eq!(g.dispatch(e),ResumeRead::Ready(Ok(Read::Eof)));
        let f=g.begin_read().unwrap();assert!(g.retire(f));assert_eq!(g.dispatch(f),ResumeRead::Ready(Ok(Read::Eof)));
        g.revoke().unwrap();assert!(g.quiescent());
    }
    let mut a=G::new(8,8).unwrap();let mut b=G::new(8,8).unwrap();
    let x=a.reserve_read().unwrap();let y=b.reserve_read().unwrap();
    let ap=ticket(a.drive().unwrap());let bp=ticket(b.drive().unwrap());
    a.complete_chunk(ap,Ok(Some(b"x\n"))).unwrap();assert_eq!(a.drive(),Ok(Drive::Published));assert!(a.retire(x));
    b.complete_chunk(bp,Ok(Some(b"y\n"))).unwrap();assert_eq!(b.drive(),Ok(Drive::Published));
    assert_eq!(G::commit_pair(&mut a,x,&mut b,y),ResumeRead::Ready(Ok(Read::Record("x".into()))));
    assert_eq!(b.open(),Err(Error::ReadBusy));assert!(b.retire(y));let s=b.open().unwrap();
    let z=b.reserve_next(s).unwrap();assert!(b.retire(z));assert_eq!(b.dispatch(z),ResumeRead::Ready(Ok(Read::Record("y".into()))));
    assert!(b.close(s));a.revoke().unwrap();b.revoke().unwrap();assert!(a.quiescent()&&b.quiescent());
}

#[test]
fn multi_selection_commit(){
 use stdin_descriptor_broker::{StdinStreamContinuation as G,ResumeRead};
 for winner in 0..3{
  let mut a=G::new(8,8).unwrap();let mut b=G::new(8,8).unwrap();let mut c=G::new(8,8).unwrap();
  let bl=b.open().unwrap();let x=a.reserve_read().unwrap();let y=b.reserve_next(bl).unwrap();let z=c.reserve_read().unwrap();
  let mut arms=[(&mut a,x),(&mut b,y),(&mut c,z)];
  for(i,(g,_))in arms.iter_mut().enumerate(){
   let t=ticket(g.drive().unwrap());let bytes=[b'a'+i as u8,b'\n'];
   g.complete_chunk(t,Ok(Some(&bytes))).unwrap();assert_eq!(g.drive(),Ok(Drive::Published));
  }
  assert_eq!(G::commit_many(&mut arms,winner),ResumeRead::Waiting);
  let (g,op)=&mut arms[winner];assert!(g.retire(*op));
  let old=arms[2].1;arms[2].1=x;
  assert_eq!(G::commit_many(&mut arms,winner),ResumeRead::Stale);arms[2].1=old;
  assert_eq!(G::commit_many(&mut arms,3),ResumeRead::Stale);
  assert_eq!(arms[winner].0.wake_token(),Some(arms[winner].1));
  assert_eq!(G::commit_many(&mut arms,winner),ResumeRead::Ready(Ok(Read::Record(((b'a'+winner as u8)as char).to_string().into_boxed_str()))));
  assert_eq!(G::commit_many(&mut arms,winner),ResumeRead::Stale);
  for(i,(g,op))in arms.iter_mut().enumerate(){if i!=winner{
   assert_eq!(g.dispatch(*op),ResumeRead::Stale);assert!(g.retire(*op));
   let n=if i==1{g.reserve_next(bl).unwrap()}else{g.begin_read().unwrap()};
   assert!(g.retire(n));assert_eq!(g.dispatch(n),ResumeRead::Ready(Ok(Read::Record(((b'a'+i as u8)as char).to_string().into_boxed_str()))));
  }}
  assert!(b.close(bl));for g in [&mut a,&mut b,&mut c]{g.revoke().unwrap();assert!(g.quiescent());}
 }
}
