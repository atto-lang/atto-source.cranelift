//! Standalone bounded authorization-cache host reference. Not guest std integration.
//! Caller must authenticate events/certificates and derive canonical partition-local IDs.
//! No eviction: recovery requires a fresh verified generation and every retained floor.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Scope { User(u64), Session(u64), Tenant(u64), Policy(u64) }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision { Invalid, CheckAuthority, ClaimsEligible }
#[derive(Clone, Copy)]
pub struct Certificate { pub generation: u64, pub cursor: u64, pub issued: u64, pub expires: u64, pub authenticated: bool }
pub struct Cache { generation: u64, cursor: u64, capacity: usize, ready: bool, floors: HashMap<Scope,u64>, last_now: u64 }
impl Cache {
    /// Only a trusted, complete, authenticated snapshot may set ready.
    pub fn from_snapshot(generation:u64,cursor:u64,capacity:usize,entries:&[(Scope,u64)],verified:bool)->Self {
        let mut s=Self{generation,cursor,capacity,ready:verified && cursor!=u64::MAX,floors:HashMap::new(),last_now:0};
        if entries.len()>capacity {s.ready=false;return s}
        for &(k,v) in entries {
            if s.floors.contains_key(&k) || s.floors.try_reserve(1).is_err() {s.ready=false;break}
            s.floors.insert(k,v);
        }
        s
    }
    pub fn apply(&mut self,generation:u64,seq:u64,key:Scope,version:u64,authenticated:bool)->bool {
        if !self.ready || !authenticated || generation!=self.generation || self.cursor.checked_add(1)!=Some(seq)
            || version<self.floors.get(&key).copied().unwrap_or(0)
            || (!self.floors.contains_key(&key) && (self.floors.len()>=self.capacity || self.floors.try_reserve(1).is_err())) {
            self.ready=false; return false;
        }
        self.floors.insert(key,version); self.cursor=seq;
        if seq==u64::MAX {self.ready=false}
        true
    }
    /// Caller must establish current authoritative completeness and trusted monotonic time.
    /// Recovery is conservative: no floor reclamation, no same-generation resurrection.
    pub fn recover(&mut self,generation:u64,cursor:u64,entries:&[(Scope,u64)],verified:bool,clock_trusted:bool,now:u64)->bool {
        if self.ready || !verified || !clock_trusted || now<self.last_now || generation<=self.generation {return false}
        let mut candidate=Self::from_snapshot(generation,cursor,self.capacity,entries,true);
        if !candidate.ready || self.floors.iter().any(|(k,v)| candidate.floors.get(k).map_or(true, |n| n<v)) {return false}
        candidate.last_now=now;
        *self=candidate;
        true
    }
    /// Required identity tuple is derived by trusted adapter, not request-selected scopes.
    pub fn check(&mut self, ids:[u64;4], versions:[u64;4], envelope_valid:bool,strong:bool,cert:Certificate,now:u64)->Decision {
        if now<self.last_now {self.ready=false}
        self.last_now=self.last_now.max(now);
        if !envelope_valid {return Decision::Invalid}
        if strong || !self.ready || !cert.authenticated || cert.generation!=self.generation || cert.cursor!=self.cursor
            || now<cert.issued || now>=cert.expires {return Decision::CheckAuthority}
        let keys=[Scope::User(ids[0]),Scope::Session(ids[1]),Scope::Tenant(ids[2]),Scope::Policy(ids[3])];
        if keys.iter().zip(versions).any(|(k,v)| v<self.floors.get(k).copied().unwrap_or(0)) {Decision::CheckAuthority}
        else {Decision::ClaimsEligible}
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn cert(cursor:u64)->Certificate {Certificate{generation:1,cursor,issued:10,expires:20,authenticated:true}}
    #[test] fn recovery_all_scopes_unsigned_boundary() {
        let keys=[Scope::User(7),Scope::Session(7),Scope::Tenant(7),Scope::Policy(7)];
        for mask in 0u32..16 {
            let floors:Vec<_>=keys.iter().enumerate().map(|(i,k)|(*k,if mask&(1<<i)!=0 {u64::MAX} else {1u64<<63})).collect();
            let versions:[u64;4]=std::array::from_fn(|i|floors[i].1);
            for omitted in 0..4 {
                let mut c=Cache::from_snapshot(1,0,4,&floors,true);
                assert!(!c.apply(1,2,keys[omitted],u64::MAX,true));
                let partial:Vec<_>=floors.iter().enumerate().filter(|(i,_)|*i!=omitted).map(|(_,v)|*v).collect();
                assert!(!c.recover(2,0,&partial,true,true,10));
                let mut rollback=floors.clone();
                rollback[omitted].1-=1;
                assert!(!c.recover(2,0,&rollback,true,true,10));
                assert!(c.recover(2,0,&floors,true,true,10));
                let fresh=Certificate{generation:2,..cert(0)};
                let mut stale=versions;
                stale[omitted]-=1;
                assert_eq!(c.check([7;4],stale,true,false,fresh,10),Decision::CheckAuthority);
                assert_eq!(c.check([7;4],versions,true,false,fresh,10),Decision::ClaimsEligible);
            }
        }
    }
    #[test] fn recovery_preserves_floors_and_clock() {
        let key=Scope::User(7);
        let mut c=Cache::from_snapshot(1,1,4,&[(key,2)],true);
        assert_eq!(c.check([7;4],[2;4],true,false,cert(1),11),Decision::ClaimsEligible);
        assert!(!c.apply(1,3,key,3,true));
        assert!(!c.recover(1,1,&[(key,2)],true,true,12));
        assert!(!c.recover(2,0,&[],true,true,12));
        assert!(!c.recover(2,0,&[(key,1)],true,true,12));
        assert!(!c.recover(2,0,&[(key,2)],false,true,12));
        assert!(!c.recover(2,0,&[(key,2)],true,false,12));
        assert!(!c.recover(2,0,&[(key,2)],true,true,10));
        assert!(c.recover(2,0,&[(key,3)],true,true,12));
        assert_eq!(c.check([7;4],[3;4],true,false,cert(0),12),Decision::CheckAuthority);
        let fresh=Certificate{generation:2,..cert(0)};
        assert_eq!(c.check([7;4],[2;4],true,false,fresh,12),Decision::CheckAuthority);
        assert_eq!(c.check([7;4],[3;4],true,false,fresh,12),Decision::ClaimsEligible);
    }
    #[test] fn all_scopes_and_cursor_fenced() {
        for key in [Scope::User(7),Scope::Session(7),Scope::Tenant(7),Scope::Policy(7)] {
            let mut c=Cache::from_snapshot(1,0,4,&[],true);
            assert_eq!(c.check([7;4],[0;4],true,false,cert(0),10),Decision::ClaimsEligible);
            assert!(c.apply(1,1,key,2,true));
            assert_eq!(c.check([7;4],[2;4],true,false,cert(0),11),Decision::CheckAuthority);
            assert_eq!(c.check([7;4],[1;4],true,false,cert(1),11),Decision::CheckAuthority);
            assert_eq!(c.check([7;4],[2;4],true,false,cert(1),11),Decision::ClaimsEligible);
            assert_eq!(c.check([7;4],[2;4],true,true,cert(1),11),Decision::CheckAuthority);
        }
    }
    #[test] fn exclusive_expiry_and_exhaustion() {
        for now in 9..=21 {
            let mut c=Cache::from_snapshot(1,0,4,&[],true);
            let expected=if (10..20).contains(&now) {Decision::ClaimsEligible} else {Decision::CheckAuthority};
            assert_eq!(c.check([7;4],[0;4],true,false,cert(0),now),expected);
        }
        let mut c=Cache::from_snapshot(1,u64::MAX-1,4,&[],true);
        assert!(c.apply(1,u64::MAX,Scope::User(7),1,true));
        assert_eq!(c.check([7;4],[1;4],true,false,cert(u64::MAX),10),Decision::CheckAuthority);
        let mut c=Cache::from_snapshot(1,u64::MAX,4,&[],true);
        assert_eq!(c.check([7;4],[0;4],true,false,cert(u64::MAX),10),Decision::CheckAuthority);
    }
    #[test] fn sticky_failure_and_expiry() {
        let mut c=Cache::from_snapshot(1,0,1,&[],true);
        assert!(c.apply(1,1,Scope::User(7),1,true));
        assert!(!c.apply(1,2,Scope::Session(7),1,true));
        assert!(!c.apply(1,2,Scope::User(7),2,true));
        assert_eq!(c.check([7;4],[2;4],true,false,cert(1),11),Decision::CheckAuthority);
        let mut c=Cache::from_snapshot(1,0,1,&[],true);
        assert_eq!(c.check([7;4],[0;4],true,false,cert(0),21),Decision::CheckAuthority);
        assert_eq!(c.check([7;4],[0;4],true,false,cert(0),15),Decision::CheckAuthority);
        let mut c=Cache::from_snapshot(1,u64::MAX,1,&[],true);
        assert!(!c.apply(1,0,Scope::User(7),1,true));
    }
}
