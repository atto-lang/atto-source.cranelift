"""Measure actual Rust parking-effect worklists without changing production source."""
from pathlib import Path
import subprocess
import sys
import tempfile


def once(s, a, b):
    if s.count(a) != 1:
        raise RuntimeError("instrumentation anchor changed: " + a)
    return s.replace(a, b)


def instrument(s, mutant=False):
    s = once(s, "Result<Vec<ParkingEffects>, &'static str>", "Result<(Vec<ParkingEffects>, Vec<usize>, usize), &'static str>")
    s = once(s, "    while let Some(callee) = queue.pop_front() {",
             "    let mut visits = vec![0usize; nodes.len()];\n"
             "    let mut scans = 0usize;\n"
             "    while let Some(callee) = queue.pop_front() {\n"
             "        visits[callee] += 1;\n"
             "        if visits[callee] > 4 { return Err(\"visit bound exceeded\"); }")
    s = once(s, "        for &caller in &reverse[callee] {",
             "        for &caller in &reverse[callee] {\n"
             "            scans += 1;\n"
             "            if scans > 4 * edges { return Err(\"scan bound exceeded\"); }")
    s = once(s, "    Ok(effects)", "    Ok((effects, visits, scans))")
    if mutant:
        s = once(s, "reverse[callee].push(caller)", "reverse[callee].extend([caller; 5])")
    return s


PROBE = r'''
#[allow(dead_code)] mod actual;
#[allow(dead_code)] mod measured;
#[allow(dead_code)] mod mutant;
type Graph = Vec<(u8, Vec<Option<usize>>)>;
fn actual_nodes(g: &Graph) -> Vec<actual::CallableParking> {
    g.iter().map(|(b,c)| actual::CallableParking {
        direct: actual::ParkingEffects { explicit_suspend: b&1!=0, runtime_park: b&2!=0, unresolved: b&4!=0 },
        calls: c.clone(),
    }).collect()
}
fn measured_nodes(g: &Graph) -> Vec<measured::CallableParking> {
    g.iter().map(|(b,c)| measured::CallableParking {
        direct: measured::ParkingEffects { explicit_suspend: b&1!=0, runtime_park: b&2!=0, unresolved: b&4!=0 },
        calls: c.clone(),
    }).collect()
}
fn oracle(g: &Graph, root: usize) -> u8 {
    let mut stack = vec![root];
    let mut seen = vec![false; g.len()];
    let mut bits = 0;
    while let Some(i) = stack.pop() {
        if seen[i] {continue}
        seen[i] = true;
        bits |= g[i].0;
        for e in &g[i].1 {
            match e { Some(j) => stack.push(*j), None => bits |= 4 }
        }
    }
    bits
}
#[derive(Default)] struct Stats { graphs: usize, rows: usize, scans: usize, max_scans: usize, max_visits: usize }
fn verify(g: &Graph, stats: &mut Stats) {
    let a = actual::infer_parking(&actual_nodes(g)).unwrap();
    let (m, visits, scans) = measured::infer_parking(&measured_nodes(g)).unwrap();
    let mut incoming = vec![0usize;g.len()];
    for (_, calls) in g {for j in calls.iter().flatten() {incoming[*j]+=1;}}
    assert_eq!(a.len(),g.len());assert_eq!(m.len(),g.len());assert_eq!(visits.len(),g.len());
    let mut predicted=0;
    for i in 0..g.len() {
        let expected=oracle(g,i);
        assert_eq!(u8::from(a[i].explicit_suspend)|u8::from(a[i].runtime_park)*2|u8::from(a[i].unresolved)*4,expected);
        assert_eq!(u8::from(m[i].explicit_suspend)|u8::from(m[i].runtime_park)*2|u8::from(m[i].unresolved)*4,expected);
        assert!((1..=4).contains(&visits[i]));
        predicted += incoming[i]*visits[i];
        stats.max_visits=stats.max_visits.max(visits[i]);
    }
    assert_eq!(scans,predicted);
    assert!(scans<=4*incoming.iter().sum::<usize>());
    stats.graphs+=1; stats.rows+=g.len();stats.scans+=scans;stats.max_scans=stats.max_scans.max(scans);
}
fn main() {
    let mut s=Stats::default();verify(&vec![],&mut s);
    for graph in 0..512usize {
        let calls: Vec<Vec<Option<usize>>>=(0..3).map(|i|(0..3).filter(|j|graph&(1<<(3*i+j))!=0).map(Some).collect()).collect();
        for seed in 0..512usize {
            let g=(0..3).map(|i|(((seed>>(3*i))&7) as u8,calls[i].clone())).collect();
            verify(&g,&mut s);
        }
        for mask in 0..8usize {
            let g=(0..3).map(|i|{let mut c=calls[i].clone();if mask&(1<<i)!=0{c.push(None)}(0,c)}).collect();
            verify(&g,&mut s);
        }
    }
    for shape in 0..3 {
        let g=(0..1024).map(|i| {
            let bits=if i%257==0 {1<<(i%3)} else {0};
            let calls=(0..16).map(|j| match shape {
                0=>Some((i+1)%1024),1=>Some(1023),
                _ if j==15&&i%7==0=>None,_=>Some((i+j*67+1)%1024)
            }).collect();
            (bits,calls)
        }).collect();
        verify(&g,&mut s);
    }
    let bad=mutant::infer_parking(&[mutant::CallableParking {direct:mutant::ParkingEffects::default(),calls:vec![Some(0)]}]);
    assert!(matches!(bad, Err("scan bound exceeded")));
    assert_eq!(s.graphs,266244);assert_eq!(s.rows,801792);assert!(s.max_visits>1&&s.max_scans>16384);
    println!("RUST_PARKING_RESOURCE_PASS graphs={} rows={} scans={} max_scans={} max_visits={} mutations=1",s.graphs,s.rows,s.scans,s.max_scans,s.max_visits);
}
'''


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: parking_resource_bound.py SOURCE_RS")
    src = Path(sys.argv[1]).resolve()
    # Copy exact production text, including its existing tests; no source edits.
    text = src.read_text()
    with tempfile.TemporaryDirectory() as tmp:
        p = Path(tmp)
        (p/'actual.rs').write_text(text)
        (p/'measured.rs').write_text(instrument(text))
        (p/'mutant.rs').write_text(instrument(text, True))
        (p/'probe.rs').write_text(PROBE)
        for opt in ('0','3'):
            subprocess.run(['rustc','--edition','2021','-D','warnings','-C','opt-level='+opt,
                            str(p/'probe.rs'),'-o',str(p/'probe')],check=True,timeout=120)
            subprocess.run([str(p/'probe')],check=True,timeout=120)
            subprocess.run(['rustc','--edition','2021','--test','-D','warnings','-C','opt-level='+opt,
                            str(src),'-o',str(p/'existing')],check=True,timeout=120)
            subprocess.run([str(p/'existing')],check=True,timeout=120)


if __name__ == '__main__':
    main()
