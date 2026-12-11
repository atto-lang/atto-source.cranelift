//! Host-only bounded Array storage. No heap allocation in the component.
//! Caller owns the buffer and serializes use. Not compiler lowering.
pub struct BoundedArray {
    cells: [i64;31], budget: i32, len: usize, cap: usize, base: usize, used: usize,
}
impl BoundedArray {
    pub fn new(budget:i32)->Self {
        let mut a=Self{cells:[0;31],budget,len:0,cap:0,base:0,used:0};
        a.reset();a
    }
    pub fn size(&self)->usize{self.len}
    pub fn capacity(&self)->usize{self.cap}
    pub fn charged_bytes(&self)->usize{self.used*8}
    pub fn add(&mut self,value:i64)->i32{
        if self.cap==0{return 12;}
        if self.len==self.cap{
            if self.cap==16{return 12;}
            let next=self.cap*2;
            if self.used+next>self.cells.len()||(self.used+next)*8>self.budget as usize{return 12;}
            self.cells.copy_within(self.base..self.base+self.len,self.used);
            self.cells[self.base..self.base+self.cap].fill(0);
            self.base=self.used;self.used+=next;self.cap=next;
        }
        self.cells[self.base+self.len]=value;self.len+=1;0
    }
    pub fn get(&self,index:i64)->Option<i64>{
        if index<0||index as u64>=self.len as u64{return None;}
        Some(self.cells[self.base+index as usize])
    }
    pub fn set(&mut self,index:i64,value:i64)->i32{
        if index<0||index as u64>=self.len as u64{return 10;}
        self.cells[self.base+index as usize]=value;0
    }
    pub fn reset(&mut self){
        self.cells.fill(0);self.len=0;self.base=0;
        self.cap=usize::from((8..=248).contains(&self.budget));self.used=self.cap;
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn native_receipt(){
        let(mut attempts,mut denials,mut checks)=(0,0,0);
        for budget in -1..=249{for history in 0..32{
            let mut a=BoundedArray::new(budget);let mut oracle=Vec::new();
            let valid=(8..=248).contains(&budget);let mut cap=usize::from(valid);let mut used=cap;
            for i in 0..20{
                let value=if i%3==0{i64::MIN}else{(history*100+i) as i64};
                let mut ok=valid;
                if ok&&oracle.len()==cap{
                    if cap==16||(used+2*cap)*8>budget as usize{ok=false;}else{used+=2*cap;cap*=2;}
                }
                assert_eq!(a.add(value),if ok{0}else{12});attempts+=1;
                if ok{oracle.push(value);}else{denials+=1;}
                assert_eq!((a.size(),a.capacity(),a.charged_bytes()),(oracle.len(),cap,used*8));
                if !oracle.is_empty(){let k=(history+i)%oracle.len();assert_eq!(a.set(k as i64,-42),0);oracle[k]=-42;}
                for (k,&v) in oracle.iter().enumerate(){assert_eq!(a.get(k as i64),Some(v));checks+=1;}
                for k in [-1,4294967296,i64::MIN,i64::MAX,oracle.len() as i64]{
                    assert_eq!(a.get(k),None);assert_eq!(a.set(k,99),10);checks+=2;
                }
                for (k,&v) in oracle.iter().enumerate(){assert_eq!(a.get(k as i64),Some(v));checks+=1;}
            }
            a.reset();assert_eq!((a.size(),a.capacity(),a.charged_bytes()),(0,usize::from(valid),usize::from(valid)*8));
            assert_eq!(a.add(42),if valid{0}else{12});if valid{assert_eq!(a.get(0),Some(42));}
        }}
        assert_eq!((attempts,denials,checks),(160640,116608,3104000));
        println!("NATIVE_BOUNDED_ARRAY_PASS attempts={attempts} denials={denials} checks={checks}");
    }
}
