import pathlib,subprocess,sys,tempfile
source=pathlib.Path("contracts/queue-delivery-v1/lease-guards.atto").read_text()
pairs=[["if now < watermark { return 0; }","if now < 0 - 1 { return 0; }"],["if deadline > now { return 0; }","if deadline > now + 1 { return 0; }"],["if now < deadline {","if now < deadline + 1 {"],["if token eq epoch {","if token > 0 {"],["if deadline < proposed { return 1; }","if deadline < proposed + 1 { return 1; }"]]
cases=[("base",source,42)]
for i,(needle,replacement) in enumerate(pairs):
    assert source.count(needle)==1
    cases.append((f"mutant-{i}",source.replace(needle,replacement),1))
with tempfile.TemporaryDirectory() as tmp:
    for name,text,expected in cases:
        p=pathlib.Path(tmp)/(name+".atto")
        p.write_text(text)
        r=subprocess.run([sys.argv[1],"run",str(p)],capture_output=True,text=True,check=True,timeout=10)
        assert r.stdout==str(expected)+"\n",(name,r.stdout,r.stderr)
print("QUEUE_DELIVERY_SCALAR_PASS cases=27 mutants=5")
