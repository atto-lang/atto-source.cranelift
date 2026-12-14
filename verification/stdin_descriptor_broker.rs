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
    for (bytes,error) in [(&b"\xff\n"[..],Error::InvalidRecord),(&b""[..],Error::SourceFailure),(&b"abcdefghi"[..],Error::SourceFailure)]{
        let mut b=B::new(8,8).unwrap();let a=b.claim(Kind::Read).unwrap();
        b.request(a).unwrap();let t=ticket(b.drive().unwrap());b.complete_chunk(t,Ok(Some(bytes))).unwrap();
        if error==Error::InvalidRecord{assert_eq!(b.drive(),Ok(Drive::Published));}
        assert_eq!(b.poll(a),Err(error));let s=b.claim(Kind::Read).unwrap();assert_eq!(b.request(s),Err(error));
        assert_eq!(b.drive(),Ok(Drive::Idle));b.revoke().unwrap();assert!(b.quiescent());
    }
}
