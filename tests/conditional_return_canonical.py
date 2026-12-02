"""Execute the identical shared source corpus through real Cranelift native objects."""
import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile

def require(ok, message):
    if not ok:
        raise RuntimeError(message)

def run(*args):
    return subprocess.run([str(x) for x in args], capture_output=True, timeout=30)

def main():
    compiler = pathlib.Path(sys.argv[1]).resolve(strict=True)
    raw = (pathlib.Path(__file__).resolve().parent / 'fixtures/conditional-return-boundaries-v1.json').read_bytes()
    blob = hashlib.sha1(('blob '+str(len(raw))+'\0').encode('ascii') + raw).hexdigest()
    require(blob == '9ddd5f69103409c0155b7fdaf0276c7c3eda0b08', 'wrong corpus')
    corpus = json.loads(raw)
    cases = corpus['cases']
    require(corpus['schemaVersion']==1 and corpus['feature']=='conditional-return-v1-boundaries', 'wrong schema')
    require(len(cases)==len({c['id'] for c in cases})==20, 'incomplete corpus')
    positive = negative = linked = 0
    with tempfile.TemporaryDirectory(prefix='cranelift-canonical-') as tmp:
        root = pathlib.Path(tmp)
        for index, case in enumerate(cases):
            folder = root / str(index)
            folder.mkdir()
            src = folder / 'guest.atto'
            src.write_bytes(case['source'].encode('utf-8'))
            result = run(compiler, 'emit-object', src)
            label = case['id']
            if case['expect']=='reject':
                require(result.returncode > 0 and not result.stdout and result.stderr.strip(), f'{label}: expected diagnostic and no object')
                negative += 1
                continue
            require(case['expect']=='accept', 'unknown outcome')
            require(result.returncode==0 and result.stdout and not result.stderr, f'{label}: {result.stderr!r}')
            expected=case['expectedReturn']
            require(type(expected) is int and 0 <= expected <= 255, 'invalid expected result')
            obj=folder/'guest.o'
            obj.write_bytes(result.stdout)
            harness=folder/'driver.c'
            harness.write_text(f"""#include <stdint.h>
extern int32_t oreslang_scalar_entry(int64_t,int64_t,int64_t,int64_t,int64_t*);
int main(void) {{
 int64_t value=1234567;
 int32_t status=oreslang_scalar_entry(0,0,0,0,&value);
 return status!=0 || value!={expected};
}}
""", encoding='ascii')
            for opt in ('-O0','-O2'):
                exe=folder/('guest'+opt)
                build=run('cc','-std=c11','-Wall','-Wextra','-Werror','-fsanitize=undefined','-fno-sanitize-recover=all',opt,harness,obj,'-o',exe)
                require(build.returncode==0 and exe.is_file(), f'{label}: link {build.stderr!r}')
                guest=run(exe)
                require(guest.returncode==0 and not guest.stdout and not guest.stderr, f'{label}: native execution failed')
                linked+=1
            positive+=1
    require((positive,negative,linked)==(10,10,20), 'incomplete execution')
    print(f'CRANELIFT_CONDITIONAL_CANONICAL_PASS accepted={positive} rejected={negative} linked={linked} blob={blob}')

if __name__=='__main__':
    main()
