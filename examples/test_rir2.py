"""Linux x86-64. Pass the compiled rir2 example as argv[1]."""
import ctypes as ct
from pathlib import Path
from random import Random
import subprocess as sp
import sys
import tempfile

tool = Path(sys.argv[1]).resolve()
rng = Random(743)
word = ct.c_uint64
header = b'RIR2 64 02\n'
for bad in [b'', header, header+b'a0001\n'*257, b'RIR2 12 02\na0001\n',
            b'RIR2 64 17\na0001\n', header+b'a0001\nx0000\n',
            *(header+row for row in (b'a0102\n', b'w0001', b'a0001\r\n',
                                     b'x00-1\n', b'\0' + b'0001\n'))]:
    result = sp.run([tool], input=bad, capture_output=True)
    if result.returncode != 1 or result.stdout:
        raise AssertionError(bad)

with tempfile.TemporaryDirectory() as tmp:
    temp = Path(tmp)
    cases = {}
    for width in (8, 16, 32, 64):
        for n in range(2, 17):
            prefix = f't{width}_{n}_'
            ops = [('asxw'[i%4], *rng.sample(range(n), 2))
                   for i in range(256 if n == 16 else n+3)]
            src = f'RIR2 {width:02} {n:02}\n' + ''.join(
                f'{op}{a:02}{b:02}\n' for op,a,b in ops)
            obj = temp / (prefix + '.o')
            obj.write_bytes(sp.check_output([tool], input=src.encode()))
            sp.run(['objcopy', '--prefix-symbols='+prefix, obj], check=True)
            cases[prefix] = width, n, ops
    lib = temp / 'cases.so'
    sp.run(['cc', '-shared', '-nostdlib', *temp.glob('*.o'), '-o', lib], check=True)
    image = ct.CDLL(str(lib))
    for prefix,(width,n,ops) in cases.items():
        mask = (1 << width)-1
        fwd, rev = [getattr(image, prefix+"rir2_"+name) for name in ('forward','inverse')]
        for fn in (fwd,rev):
            fn.argtypes = [ct.POINTER(word)]
            fn.restype = None
        for trial in range(128):
            initial = [mask if trial == 0 else rng.getrandbits(width) for _ in range(n)]
            state = initial.copy()
            for op,a,b in ops:
                x,y = state[a],state[b]
                if op == 'w':
                    state[a],state[b] = y,x
                else:
                    state[a] = {'a':x+y,'s':x-y,'x':x^y}[op] & mask
            buf = (word*(n+2))(123, *initial, 321)
            ptr = ct.cast(ct.byref(buf, 8), ct.POINTER(word))
            fwd(ptr)
            if list(buf) != [123,*state,321]:
                raise AssertionError((prefix,trial,'forward'))
            rev(ptr)
            if list(buf) != [123,*initial,321]:
                raise AssertionError((prefix,trial,'inverse'))
print('PASS 60 profiles x 128 states, 11 invalid programs')

