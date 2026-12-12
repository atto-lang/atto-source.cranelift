#!/usr/bin/env python3
"""Independent finite abstract reference; not a test of Cranelift source."""
from collections import deque, Counter
from dataclasses import dataclass, replace

@dataclass(frozen=True)
class State:
    cancelled: bool = False
    closed: bool = False
    readers: int = 0
    writer: bool = False
    pending: bool = False
    length: int = 0
    generation: int = 1

EVENTS = ('read','write','begin','cancel','release-read','release-write','commit','fault','finish')

def step(s, event, cap, maxgen):
    idle = s.readers == 0 and not s.writer and not s.pending
    open_ = not s.closed and not s.cancelled
    if event == 'read' and open_ and not s.writer and not s.pending and s.readers < 2:
        return replace(s, readers=s.readers+1)
    if event == 'write' and open_ and idle:
        return replace(s, writer=True)
    if event == 'begin' and open_ and idle and s.length < cap and s.generation < maxgen:
        return replace(s,pending=True)
    if event == 'cancel': return replace(s,cancelled=True)
    if event == 'release-read' and s.readers: return replace(s,readers=s.readers-1)
    if event == 'release-write' and s.writer: return replace(s,writer=False)
    if event == 'commit' and s.pending:
        return replace(s,pending=False,length=s.length+1,generation=s.generation+1)
    if event == 'fault' and s.pending: return replace(s,pending=False)
    if event == 'finish' and not s.closed and idle: return replace(s,closed=True)
    return s

def validate(s,cap,maxgen):
    assert 0 <= s.readers <= 2
    assert not s.writer or not s.readers
    assert not s.pending or (not s.readers and not s.writer and s.length<cap and s.generation<maxgen)
    assert not s.closed or not (s.readers or s.writer or s.pending)
    assert 0<=s.length<=cap and 1<=s.generation<=maxgen

def verify(s,t,e,cap,maxgen):
    validate(t,cap,maxgen)
    assert not s.cancelled or t.cancelled
    assert not s.closed or t.closed
    if (s.cancelled or s.closed) and e in ('read','write','begin'): assert s==t
    if e=='cancel': assert t==replace(s,cancelled=True)
    if e=='finish' and (s.readers or s.writer or s.pending): assert s==t
    if e=='commit' and s.pending:
        assert t==replace(s,pending=False,length=s.length+1,generation=s.generation+1)
    else: assert (s.length,s.generation)==(t.length,t.generation)
    if e=='fault' and s.pending: assert t==replace(s,pending=False)

totals=Counter()
for cap in range(1,5):
    for maxgen in range(1,6):
        initial=State(); seen={initial}; todo=deque([initial]); witnesses=set(); edges=0
        while todo:
            s=todo.popleft(); validate(s,cap,maxgen)
            for e in EVENTS:
                t=step(s,e,cap,maxgen); verify(s,t,e,cap,maxgen); edges+=1
                if s.cancelled and s.pending and e=='commit' and t.length>s.length: witnesses.add('cancelled-append-commit')
                if s.cancelled and s.readers and e=='release-read' and t.readers<s.readers: witnesses.add('cancelled-reader-release')
                if s.cancelled and not s.closed and e=='finish' and t.closed: witnesses.add('cancelled-scope-finish')
                if s.pending and e=='fault' and not t.pending: witnesses.add('fault-settlement')
                if t not in seen: seen.add(t); todo.append(t)
        expected={'cancelled-reader-release','cancelled-scope-finish'}
        if maxgen>1: expected|={'cancelled-append-commit','fault-settlement'}
        assert witnesses==expected,(cap,maxgen,witnesses)
        totals.update(configurations=1,states=len(seen),edges=edges,witnesses=len(witnesses))
print('FINITE_REFERENCE_PASS',dict(totals))
