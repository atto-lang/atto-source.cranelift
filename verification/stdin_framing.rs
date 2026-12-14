#[path="../src/stdin_byte_framer.rs"] mod stdin_byte_framer;
#[path="../src/stdin_lease_host.rs"] mod stdin_lease_host;
use stdin_byte_framer::{StdinByteFramer,Status::*};
use stdin_lease_host::{StdinLeaseHost,Kind,Read,Error};
type Outcome=Result<Vec<Vec<u8>>,Vec<Vec<u8>>>;
fn oracle(data:&[u8],limit:usize)->Outcome {
    let mut out=vec![]; let mut start=0;
    for i in 0..=data.len() {
        if i<data.len() && data[i]!=10 {continue}
        if i==data.len() && i==start {break}
        let mut end=i;
        if i<data.len() && end>start && data[end-1]==13 {end-=1}
        if end-start>limit {return Err(out)}
        out.push(data[start..end].to_vec());start=i+1;
    }
    Ok(out)
}
fn actual(data:&[u8],limit:usize,mask:usize,empty:bool)->Outcome {
    let mut f=StdinByteFramer::new(limit).unwrap();
    let mut out=vec![];let mut start=0;
    if empty {assert_eq!(f.feed(&[]).status,NeedInput);}
    for end in 1..=data.len() {
        if end<data.len() && mask&(1<<(end-1))==0 {continue}
        while start<end {
            let step=f.feed(&data[start..end]);
            assert!(step.consumed>0 && step.consumed<=end-start);
            start+=step.consumed;
            match step.status {
                Quota=>{assert_eq!(f.finish(),Quota);assert_eq!(f.feed(&[]).status,Quota);return Err(out)}
                Record=>{assert_eq!(f.feed(&data[start..end]).status,Busy);assert_eq!(f.finish(),Busy);
                    out.push(f.record().unwrap().to_vec());assert!(f.acknowledge());assert!(!f.acknowledge());}
                NeedInput=>{}, other=>panic!("{other:?}"),
            }
        }
    }
    match f.finish() {
        Quota=>{assert_eq!(f.finish(),Quota);return Err(out)}
        Record=>{out.push(f.record().unwrap().to_vec());assert!(f.acknowledge());}
        Eof=>{},other=>panic!("{other:?}"),
    }
    assert_eq!(f.finish(),Eof);assert_eq!(f.feed(&[]).status,Eof);Ok(out)
}
#[test] fn exhaustive_framing() {
    let alphabet=[0,10,13,65,0xc2,0xa2,0xff];let mut count=0;
    for n in 0usize..=4 {
        for w in 0..7usize.pow(n as u32) {
            let mut v=w;let mut data=vec![0;n];
            for b in &mut data {*b=alphabet[v%7];v/=7;}
            for limit in 1..=3 {for mask in 0..1usize<<n.saturating_sub(1) {for empty in [false,true] {
                assert_eq!(actual(&data,limit,mask,empty),oracle(&data,limit));count+=1;
            }}}
        }
    }
    assert_eq!(count,124116);println!("PASS {count} exhaustive framing comparisons");
}
#[test] fn limits_and_os_pipe() {
    assert!(StdinByteFramer::new(0).is_none());assert!(StdinByteFramer::new(65537).is_none());
    let mut data=vec![65;65536];data.extend_from_slice(b"\r\n");
    let mut f=StdinByteFramer::new(65536).unwrap();assert_eq!(f.feed(&data).status,Record);
    assert_eq!(f.record().unwrap().len(),65536);assert!(f.acknowledge());assert_eq!(f.finish(),Eof);
    let child=std::process::Command::new("sh").args(["-c","printf 'a\\r\\n\\nlast'"]).output().unwrap();
    assert!(child.status.success());assert_eq!(actual(&child.stdout,8,127,true),Ok(vec![b"a".to_vec(),vec![],b"last".to_vec()]));
}
#[test] fn cancellation_composition() {
    let data="😀\r\n\nlast".as_bytes();
    for cut in 0..6 {for before in [false,true] {
        let mut f=StdinByteFramer::new(8).unwrap();let mut h=StdinLeaseHost::new(8).unwrap();
        let a=h.claim(Kind::Stream).unwrap();assert_eq!(h.request(a),Ok(Read::Pending));
        let p=h.start().unwrap().unwrap();assert_eq!(f.feed(&data[..cut]).status,NeedInput);
        assert!(h.cancel(a));
        let b=if before {let b=h.claim(Kind::Read).unwrap();assert_eq!(h.request(b),Ok(Read::Pending));assert_eq!(h.start(),Ok(None));Some(b)}else{None};
        let step=f.feed(&data[cut..]);assert_eq!(step.status,Record);assert_eq!(step.consumed,6-cut);
        h.complete(p,Ok(f.record())).unwrap();assert!(f.acknowledge());
        assert_eq!(h.complete(p,Ok(None)),Err(Error::StalePhysical));assert_eq!(h.poll(a),Err(Error::StaleLease));
        let r=match b {Some(b)=>h.poll(b),None=>{let b=h.claim(Kind::Read).unwrap();h.request(b)}};
        assert_eq!(r,Ok(Read::Record("😀".into())));
        let s=h.claim(Kind::Stream).unwrap();assert_eq!(h.request(s),Ok(Read::Pending));
        let p=h.start().unwrap().unwrap();assert_eq!(f.feed(&data[6..]).consumed,1);
        h.complete(p,Ok(f.record())).unwrap();assert!(f.acknowledge());assert_eq!(h.poll(s),Ok(Read::Record("".into())));
        assert_eq!(h.request(s),Ok(Read::Pending));let p=h.start().unwrap().unwrap();
        assert_eq!(f.feed(&data[7..]).status,NeedInput);assert_eq!(f.finish(),Record);
        h.complete(p,Ok(f.record())).unwrap();assert!(f.acknowledge());assert_eq!(h.poll(s),Ok(Read::Record("last".into())));
        assert_eq!(h.request(s),Ok(Read::Pending));let p=h.start().unwrap().unwrap();assert_eq!(f.finish(),Eof);
        h.complete(p,Ok(None)).unwrap();assert_eq!(h.poll(s),Ok(Read::Eof));assert!(!h.accounting().physical);
    }}
}
