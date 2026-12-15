//! Fixed-roster host voter reference shared with Rust backend; not Cranelift lowering.
use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub type Id = [u8;16];
pub type Value = [u8;32];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prior { pub ballot:u64, pub value:Value }
#[derive(Clone, Copy, Debug)]
pub struct PrepareVote {
    pub signer:Id, pub ballot:u64, pub prior:Option<Prior>, pub signature:[u8;64],
}
#[derive(Clone, Copy, Debug)]
pub struct AcceptVote {
    pub signer:Id, pub ballot:u64, pub value:Value, pub signature:[u8;64],
}
#[derive(Debug, PartialEq, Eq)]
pub enum Reject { Roster, Scope, Count, Signer, Duplicate, Signature, Prior, Conflict }

pub struct Roster {
    domain:Id, digest:Value, members:BTreeMap<Id,VerifyingKey>,
}
impl Roster {
    /// Configuration must come from trusted enrollment, not a peer message.
    pub fn new(domain:Id, entries:&[(Id,[u8;32])]) -> Result<Self,Reject> {
        if domain==[0;16] || !(3..=31).contains(&entries.len()) { return Err(Reject::Roster); }
        let mut members=BTreeMap::new();let mut keys=BTreeSet::new();
        for (id,bytes) in entries {
            let key=VerifyingKey::from_bytes(bytes).map_err(|_| Reject::Roster)?;
            if *id==[0;16] || key.is_weak() || !keys.insert(*bytes) || members.insert(*id,key).is_some() {
                return Err(Reject::Roster);
            }
        }
        let mut hash=Sha256::new();
        hash.update(b"atto-reference-roster-v1");hash.update(domain);
        hash.update([members.len() as u8]);
        for (id,key) in &members { hash.update(id);hash.update(key.as_bytes()); }
        Ok(Self{domain,digest:hash.finalize().into(),members})
    }
    pub fn digest(&self)->Value {self.digest}
    fn prefix(&self, kind:u8, signer:Id, ballot:u64)->Vec<u8>{
        let mut out=b"atto-reference-vote-v1".to_vec();
        out.push(kind);out.extend(self.domain);out.extend(self.digest);
        out.extend(signer);out.extend(ballot.to_be_bytes());out
    }
    /// Sign only after the corresponding acceptor state is durably committed.
    pub fn prepare_message(&self, signer:Id, ballot:u64, prior:Option<Prior>)->Vec<u8>{
        let mut out=self.prefix(1,signer,ballot);
        match prior {None=>out.push(0),Some(p)=>{out.push(1);out.extend(p.ballot.to_be_bytes());out.extend(p.value);}}
        out
    }
    /// Phase tags separate prepare evidence from actual acceptance.
    pub fn accept_message(&self, signer:Id, ballot:u64, value:Value)->Vec<u8>{
        let mut out=self.prefix(2,signer,ballot);out.extend(value);out
    }
    fn count(&self,n:usize,ballot:u64)->Result<(),Reject>{
        if ballot==0{return Err(Reject::Scope)}
        if n<=self.members.len()/2||n>self.members.len(){return Err(Reject::Count)}
        Ok(())
    }
    fn verify(&self,seen:&mut BTreeSet<Id>,id:Id,msg:&[u8],sig:&[u8;64])->Result<(),Reject>{
        let key=self.members.get(&id).ok_or(Reject::Signer)?;
        if !seen.insert(id){return Err(Reject::Duplicate)}
        key.verify_strict(msg,&Signature::from_bytes(sig)).map_err(|_|Reject::Signature)
    }
    pub fn select(&self,ballot:u64,votes:&[PrepareVote],fallback:Value)->Result<Value,Reject>{
        self.count(votes.len(),ballot)?;
        let mut seen=BTreeSet::new();let mut accepted=BTreeMap::new();
        for v in votes {
            if v.ballot!=ballot{return Err(Reject::Scope)}
            self.verify(&mut seen,v.signer,&self.prepare_message(v.signer,v.ballot,v.prior),&v.signature)?;
            if let Some(p)=v.prior {
                if p.ballot==0||p.ballot>ballot{return Err(Reject::Prior)}
                if let Some(old)=accepted.insert(p.ballot,p.value){
                    if old!=p.value{return Err(Reject::Conflict)}
                }
            }
        }
        Ok(accepted.last_key_value().map_or(fallback,|(_,v)|*v))
    }
    pub fn certify(&self,ballot:u64,value:Value,votes:&[AcceptVote])->Result<Certificate,Reject>{
        self.count(votes.len(),ballot)?;
        let mut seen=BTreeSet::new();
        for v in votes{
            if v.ballot!=ballot||v.value!=value{return Err(Reject::Scope)}
            self.verify(&mut seen,v.signer,&self.accept_message(v.signer,v.ballot,v.value),&v.signature)?;
        }
        Ok(Certificate{domain:self.domain,roster:self.digest,ballot,value})
    }
}
/// Historical agreement evidence, not a current leadership lease or mutation permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Certificate{domain:Id,roster:Value,ballot:u64,value:Value}
impl Certificate{
    pub fn domain(&self)->Id{self.domain}
    pub fn roster(&self)->Value{self.roster}
    pub fn ballot(&self)->u64{self.ballot}
    pub fn value(&self)->Value{self.value}
}

mod durable_acceptor;

// Historical verification against trusted immutable roster descriptors.
// A peer cannot install a roster. No current lease or mutation authority
// is returned; callers must separately enforce the resource fence.
pub struct HistoricalRosters {
    domain: Id,
    rosters: BTreeMap<u64,Roster>,
}
impl HistoricalRosters {
    pub fn new(domain:Id, descriptors:Vec<(u64,Roster,Value)>)->Result<Self,Reject>{
        if domain==[0;16]||descriptors.is_empty()||descriptors.len()>64{return Err(Reject::Roster)}
        let mut rosters=BTreeMap::new();
        for (version,roster,pinned) in descriptors{
            if version==0||roster.domain!=domain||roster.digest()!=pinned||rosters.insert(version,roster).is_some(){return Err(Reject::Roster)}
        }
        Ok(Self{domain,rosters})
    }
    pub fn certify(&self,version:u64,expected_digest:Value,ballot:u64,value:Value,votes:&[AcceptVote])->Result<Certificate,Reject>{
        let r=self.rosters.get(&version).ok_or(Reject::Roster)?;
        if r.domain!=self.domain||r.digest()!=expected_digest{return Err(Reject::Scope)}
        r.certify(ballot,value,votes)
    }
}
#[cfg(test)]
mod historical_roster_tests{
    use super::*;
    use ed25519_dalek::{Signer,SigningKey};
    fn roster(ids:&[u8])->Roster{
        Roster::new([7;16],&ids.iter().map(|i|([*i;16],SigningKey::from_bytes(&[*i;32]).verifying_key().to_bytes())).collect::<Vec<_>>()).unwrap()
    }
    fn votes(r:&Roster,ids:&[u8])->Vec<AcceptVote>{
        ids.iter().map(|i|{let signer=[*i;16];let ballot=u64::MAX;let value=[9;32];
            AcceptVote{signer,ballot,value,signature:SigningKey::from_bytes(&[*i;32]).sign(&r.accept_message(signer,ballot,value)).to_bytes()}
        }).collect()
    }
    #[test]
    fn historical_descriptor_binding(){
        let old=roster(&[1,2,3,4,5]);let new=roster(&[4,5,6,7,8]);let a=old.digest();let b=new.digest();
        let ov=votes(&old,&[1,4,5]);let nv=votes(&new,&[4,5,6]);
        assert!(HistoricalRosters::new([7;16],vec![(1,roster(&[1,2,3,4,5]),b)]).is_err());
        assert!(HistoricalRosters::new([7;16],vec![(1,roster(&[1,2,3,4,5]),a),(1,roster(&[4,5,6,7,8]),b)]).is_err());
        assert!(HistoricalRosters::new([8;16],vec![(1,roster(&[1,2,3,4,5]),a)]).is_err());
        let h=HistoricalRosters::new([7;16],vec![(1,old,a),(2,new,b)]).unwrap();
        assert_eq!(h.certify(1,a,u64::MAX,[9;32],&ov).unwrap().roster(),a);
        assert_eq!(h.certify(2,b,u64::MAX,[9;32],&nv).unwrap().roster(),b);
        assert!(h.certify(0,a,u64::MAX,[9;32],&ov).is_err());
        assert!(h.certify(3,b,u64::MAX,[9;32],&nv).is_err());
        assert!(h.certify(2,a,u64::MAX,[9;32],&ov).is_err());
        assert!(h.certify(2,b,u64::MAX,[9;32],&ov).is_err());
        assert!(h.certify(1,a,u64::MAX,[9;32],&[ov[0],nv[0],nv[1]]).is_err());
        assert!(h.certify(1,a,u64::MAX,[9;32],&ov[..2]).is_err());
        println!("HISTORICAL_ROSTER_REFERENCE_PASS old=1 new=1 negative=9 guest_atto=0");
    }
    #[test]
    fn historical_roster_three_and_five_voter_subset_parity(){
        let ids:[&[u8];3]=[&[1,2,3,4,5],&[4,5,6,7,8],&[4,5,6]];
        // Independent Python cryptography Ed25519 raw public-key / SHA256 goldens.
        let golden=[
            "94a82823d4e500a409bc33691f09328b0ff5bcfd5340d509aee51ecf5e4fa01e",
            "99d342acd117036806ce0c85ed98ca0e28a7cda7fba29c8fac8facce5542535c",
            "2733cab9b5cbedb3b11951340423ac849965107133fa515076609e01aa8c3d6c",
        ];
        let mut descriptors=Vec::new();
        let mut all_votes=Vec::new();
        for (i,ids) in ids.iter().enumerate(){
            let r=roster(ids);let digest=r.digest();
            assert_eq!(digest.iter().map(|b|format!("{b:02x}")).collect::<String>(),golden[i]);
            all_votes.push(votes(&r,ids));
            descriptors.push(((i+1) as u64,r,digest));
        }
        let digests:Vec<_>=descriptors.iter().map(|x|x.2).collect();
        let h=HistoricalRosters::new([7;16],descriptors).unwrap();
        let mut checked=0;
        for (i,all) in all_votes.iter().enumerate(){
            for mask in 0usize..1usize<<all.len(){
                let subset:Vec<_>=all.iter().enumerate().filter(|(j,_)|mask&(1usize<<j)!=0).map(|(_,v)|*v).collect();
                assert_eq!(h.certify((i+1) as u64,digests[i],u64::MAX,[9;32],&subset).is_ok(),subset.len()>all.len()/2);
                checked+=1;
            }
        }
        // The same two voter identities exist in the previous five-voter roster.
        // Their old signatures cannot satisfy the new three-voter quorum.
        assert!(h.certify(3,digests[2],u64::MAX,[9;32],&all_votes[1][..2]).is_err());
        assert!(h.certify(2,digests[1],u64::MAX,[9;32],&all_votes[2]).is_err());
        let good=&all_votes[2];
        for bit in 0..512{
            let mut pair=[good[0],good[1]];
            pair[1].signature[bit/8]^=1<<(bit%8);
            assert_eq!(h.certify(3,digests[2],u64::MAX,[9;32],&pair),Err(Reject::Signature));
        }
        assert_eq!(checked,72);
        println!("HISTORICAL_ROSTER_SUBSET_PARITY_PASS subsets=72 goldens=3 bitflips=512 cross_roster=2 guest_atto=0");
    }

}
