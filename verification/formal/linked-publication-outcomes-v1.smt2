; Abstract publication outcomes: local fs, cooperating writer, atomic rename.
; Visibility is not crash durability. No physical filesystem refinement claim.
(set-logic QF_LIA)
(declare-const old Int)
(declare-const candidate Int)
(declare-const fileSync Bool)
(declare-const renameOk Bool)
(declare-const dirSync Bool)
(assert (distinct old candidate))
(assert (=> renameOk fileSync))
(assert (=> dirSync renameOk))
(define-fun visible () Int (ite renameOk candidate old))
(define-fun success () Bool (and fileSync renameOk dirSync))
; Failure before rename preserves visible old generation.
(push)(assert (not renameOk))(assert (distinct visible old))(check-sat)(pop)
; Successful publication implies file and directory sync plus visibility.
(push)(assert success)(assert (or (not fileSync) (not dirSync) (distinct visible candidate)))(check-sat)(pop)
; No complete candidate is visible without file sync in this abstraction.
(push)(assert (= visible candidate))(assert (not fileSync))(check-sat)(pop)
; A reported failure after rename may have already replaced old bytes.
(push)(assert renameOk)(assert (not dirSync))(assert (not success))(assert (= visible candidate))(check-sat)(pop)
; A failure before rename is feasible.
(push)(assert fileSync)(assert (not renameOk))(assert (= visible old))(check-sat)(pop)
; Success is feasible.
(push)(assert success)(assert (= visible candidate))(check-sat)(pop)
; Last-writer publication alone does not prove monotonically increasing source revision.
(declare-const firstRevision Int)
(declare-const secondRevision Int)
(push)(assert success)(assert (> firstRevision secondRevision))(check-sat)(pop)
