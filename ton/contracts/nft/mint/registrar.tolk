import "claims"
import "drawing"
import "issuance"
import "registry"
import "routing"

struct Binding {
    root: address
    controller: address
    config: Cell<Route>
    book: cell
}

struct (0x42494e44) Bind {
    binding: Cell<Binding>
}

struct (0x55504752) Upgrade {
    expected: uint32
    prior: uint256
    next: cell
}

struct (0x50524550) Ready {
    issuance: uint64
    id: uint256
}

struct (0x434d4954) Commit {
    issuance: uint64
    id: uint256
}

struct Job {
    request: uint64
    key: uint256
    until: uint32
    weight: uint16
    draft: Cell<Issue>?
    name: Cell<Grant>?
    phase: uint8
}

const CHECK = 1
const NAMING = 2
const WAITING = 3
const FINALIZING = 4
const ARCHIVING = 5
const CANCELLING = 6

struct Registrar {
    bootstrap: address
    commissionedBy: uint32
    births: map<uint8, uint64>
    kind: uint8
    slot: uint8
    binding: Cell<Binding>?
    count: uint14
    seen: uint16
    budget: uint16
    version: uint32
    pending: map<uint256, Cell<Job>>
    entries: map<uint256, slice>
}

fun notify(dest: address, id: uint256, request: uint64, pages: cell?) {
    createMessage({ dest, value: 0, bounce: BounceMode.NoBounce, body: Issued {
            request,
            id,
            pages,
        } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

// No root balance observation on the distributed path. The pricing
// policy disables root grants; the immutable directory is prepaid.
fun receipt(s: Saved, drawingHost: address): cell {
    val dest = Pages {
        drawings: drawingHost,
        names: s.name.page,
    };
    val facts = RegistryFacts {
        collectionBalance: 0,
        fixedCells: 512,
        drawing: s.drawing,
        name: s.name.reading,
    };
    return Registration {
        destinations: dest,
        owner: null,
        facts: facts.toCell(),
    }.toCell();
}

fun ask(c: Route, id: uint256, j: Job) {
    val body = Ask {
        id,
        key: j.key,
        request: j.request,
        until: j.until,
        action: j.phase == CANCELLING ? RELEASE : RESERVE,
    };
    createMessage({ dest: names(c, j.key), value: 0, bounce: BounceMode.NoBounce, body }).send(
        SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
    );
}

fun save(mutate p: Registrar, id: uint256, j: Job) {
    p.pending.set(id, j.toCell());
    contract.setData(p.toCell());
}

fun finish(mutate p: Registrar, b: Binding, id: uint256, j: Job, reg: cell?) {
    p.pending.delete(id);
    p.budget -= j.weight;
    contract.setData(p.toCell());
    notify(b.controller, id, j.request, reg);
}

fun persist(mutate p: Registrar, b: Binding, id: uint256, mutate j: Job, base: int) {
    val q = Ask {
        id,
        key: j.key,
        request: j.request,
        until: j.until,
        action: SAVE,
        grant: j.name,
    };
    if (p.count >= PAGE_SIZE) {
        j.phase = ARCHIVING;
        forward(b.book, 4, p.births, q);
        save(mutate p, id, j);
        return;
    }
    val s = Saved.fromCell(write(mutate p.entries, mutate p.count, q, base)!);
    finish(mutate p, b, id, j, receipt(s, contract.getAddress()));
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) {
        return;
    }
    var p = Registrar.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x42494e44) {
        assert (
            p.binding == null && blockchain.now() <= p.commissionedBy &&
            in.senderAddress == p.bootstrap
        ) throw 413;
        val initial = Bind.fromSlice(in.body).binding;
        val routes = initial.load().config.load();
        val assigned = p.kind == 0
            ? routes.issuers.mustGet(p.slot, 413)
            : routes.names.mustGet(p.slot, 413);
        assert (assigned == contract.getAddress()) throw 413;
        p.binding = initial;
        contract.setData(p.toCell());
        return;
    }
    if (op == 0x55504752) {
        val u = Upgrade.fromSlice(in.body);
        assert (
            in.senderAddress == p.bootstrap && p.binding != null && p.version == u.expected &&
            u.prior == contract.getCode().hash()
        ) throw 413;
        p.version += 1;
        contract.setData(p.toCell());
        contract.setCodePostponed(u.next);
        return;
    }
    val b = p.binding!.load();
    val c = b.config.load();
    val base = contract.getOriginalBalance() - in.valueCoins;
    if (op == 0x50414745) {
        opened(
            b.book,
            4,
            mutate p.seen,
            mutate p.births,
            Opened.fromSlice(in.body),
            in.senderAddress,
        );
        contract.setData(p.toCell());
        return;
    }
    if (p.kind == 1) {
        if (op == 0x43414e53) {
            val a = Ack.fromSlice(in.body);
            val q = a.query.load();
            verify(b.book, 4, p.seen, q, in.senderAddress);
            createMessage({ dest: registrar(
                    c,
                    q.id,
                ), value: 0, bounce: BounceMode.NoBounce, body: a }).send(
                SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
            );
            return;
        }
        val q = Ask.fromSlice(in.body);
        assert (
            nameOp(q) && names(c, q.key) == contract.getAddress() &&
            registrar(c, q.id) == in.senderAddress
        ) throw 413;
        if (descend(p.entries, p.count, p.seen, 4, q)) {
            forward(b.book, 4, p.births, q);
        } else {
            val v = write(mutate p.entries, mutate p.count, q, base);
            answer(in.senderAddress, q, v);
        }
        contract.setData(p.toCell());
        return;
    }
    if (op == 0x49534654) {
        assert (in.senderAddress == b.controller) throw 413;
        val report = ReportIssue.fromSlice(in.body);
        val x = report.issue.load();
        assert (
            x.id == report.id && x.request == report.request && x.owner == report.owner &&
            registrar(c, x.id) == contract.getAddress()
        ) throw 413;
        assert (report.template == null || report.template == c.template.hash()) throw 416;
        assert (blockchain.now() < in.createdAt + DELIVERY_WINDOW && x.unit > 0) throw 417;
        if (p.entries.exists(x.id) || p.pending.exists(x.id)) {
            notify(b.controller, x.id, x.request, null);
            return;
        }
        val (weight, _, _) = report.issue.calculateSizeStrict(2560);
        assert (p.budget + weight + 6 <= 24000) throw 412;
        var j = Job {
            request: x.request,
            key: x.key,
            until: in.createdAt + 2 * DELIVERY_WINDOW,
            weight: (weight + 6) as uint16,
            draft: report.issue,
            name: null,
            phase: NAMING,
        };
        p.budget += j.weight;
        if ((p.seen & (1 << digit(x.id, 4))) != 0) {
            j.phase = CHECK;
            forward(
                b.book,
                4,
                p.births,
                Ask {
                    id: x.id,
                    key: x.key,
                    request: x.request,
                    until: j.until,
                    action: QUERY,
                },
            );
        } else {
            ask(c, x.id, j);
        }
        save(mutate p, x.id, j);
        return;
    }
    if (op == 0x43414e53) {
        val a = Ack.fromSlice(in.body);
        val q = a.query.load();
        if (!nameOp(q)) {
            verify(b.book, 4, p.seen, q, in.senderAddress);
            if (q.action == RETRY) {
                var reg: cell? = null;
                if (a.value != null) {
                    val old = Saved.fromCell(a.value!);
                    if (old.request == q.request) {
                        reg = receipt(old, a.page);
                    }
                }
                notify(b.controller, q.id, q.request, reg);
                return;
            }
        } else {
            assert (in.senderAddress == names(c, q.key)) throw 413;
        }
        var j = p.pending.mustGet(q.id, 417).load();
        assert (j.request == q.request && j.key == q.key) throw 417;
        if (q.action == QUERY) {
            assert (j.phase == CHECK) throw 417;
            if (a.value != null) {
                finish(mutate p, b, q.id, j, null);
                return;
            }
            j.phase = NAMING;
            save(mutate p, q.id, j);
            ask(c, q.id, j);
            return;
        }
        if (q.action == SAVE) {
            val s = Saved.fromCell(a.value!);
            assert (j.phase == ARCHIVING && s.request == q.request && s.key == j.key) throw 417;
            finish(mutate p, b, q.id, j, receipt(s, a.page));
            return;
        }
        assert (
            (j.phase == NAMING && q.action == RESERVE) ||
            (j.phase == CANCELLING && q.action == RELEASE)
        ) throw 417;
        if (a.value == null) {
            finish(mutate p, b, q.id, j, null);
            return;
        }
        val x = j.draft!.load();
        val (codeCells, _, _) = c.template.calculateSizeStrict(256);
        val funding = x.unit * (codeCells + x.dataCells + 1);
        assert (
            blockchain.now() < j.until - DELIVERY_WINDOW && in.valueCoins >= funding + grams("0.05")
        ) throw 412;
        j.draft = null;
        j.phase = WAITING;
        j.name = Grant {
            page: a.page,
            reading: Reading.fromCell(a.value!),
        }.toCell();
        save(mutate p, q.id, j);
        val activation = Activate {
            issuance: q.request,
            id: q.id,
            owner: x.owner,
            funding,
            template: c.template,
            artwork: x.artwork,
            content: x.content,
        };
        createMessage({ dest: itemAddress(
                c,
                b.root,
                q.id,
            ), value: 0, bounce: BounceMode.RichBounceOnlyRootCell, body: activation }).send(
            SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL,
        );
        return;
    }
    if (op == 0x5245434e) {
        val q = Reconcile.fromSlice(in.body);
        assert (
            in.senderAddress == b.controller && blockchain.now() >= q.due &&
            registrar(c, q.id) == contract.getAddress()
        ) throw 413;
        val old = p.entries.get(q.id);
        if (old.isFound) {
            val s = Saved.fromSlice(old.loadValue());
            notify(
                b.controller,
                q.id,
                q.request,
                s.request == q.request ? receipt(s, contract.getAddress()) : null,
            );
            return;
        }
        val e = p.pending.get(q.id);
        if (!e.isFound || e.loadValue().load().request != q.request) {
            if ((p.seen & (1 << digit(q.id, 4))) != 0) {
                forward(
                    b.book,
                    4,
                    p.births,
                    Ask {
                        id: q.id,
                        key: 0,
                        request: q.request,
                        until: q.due,
                        action: RETRY,
                    },
                );
            } else {
                notify(b.controller, q.id, q.request, null);
            }
            return;
        }
        var j = e.loadValue().load();
        assert (blockchain.now() >= j.until) throw 417;
        if (j.phase == CHECK) {
            finish(mutate p, b, q.id, j, null);
            return;
        }
        if (j.phase == ARCHIVING) {
            persist(mutate p, b, q.id, mutate j, base);
            return;
        }
        if (j.phase == NAMING || j.phase == CANCELLING) {
            j.phase = CANCELLING;
            save(mutate p, q.id, j);
            ask(c, q.id, j);
            return;
        }
        createMessage({
            dest: itemAddress(c, b.root, q.id),
            value: 0,
            bounce: BounceMode.Only256BitsOfBody,
            body: Seal {
                issuance: q.request,
                id: q.id,
            },
        }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    if (op == 0x4e534541) {
        val q = Uninstalled.fromSlice(in.body);
        var j = p.pending.mustGet(q.id, 417).load();
        assert (
            in.senderAddress == itemAddress(c, b.root, q.id).calculateAddress() &&
            j.request == q.issuance &&
            j.phase == WAITING &&
            q.observed >= j.until
        ) throw 417;
        j.phase = CANCELLING;
        save(mutate p, q.id, j);
        ask(c, q.id, j);
        return;
    }
    if (op == 0x50524550) {
        val q = Ready.fromSlice(in.body);
        var j = p.pending.mustGet(q.id, 417).load();
        assert (
            in.senderAddress == itemAddress(c, b.root, q.id).calculateAddress() &&
            j.request == q.issuance &&
            (j.phase == WAITING || j.phase == FINALIZING)
        ) throw 417;
        j.phase = FINALIZING;
        save(mutate p, q.id, j);
        createMessage({ dest: in.senderAddress, value: 0, bounce: BounceMode.NoBounce, body: Commit {
                issuance: q.issuance,
                id: q.id,
            } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    val q = Sealed.fromSlice(in.body);
    assert (in.senderAddress == itemAddress(c, b.root, q.id).calculateAddress()) throw 413;
    var j = p.pending.mustGet(q.id, 417).load();
    assert (j.request == q.issuance && j.phase == FINALIZING) throw 417;
    persist(mutate p, b, q.id, mutate j, base);
}

get fun locate(key: uint256): (cell?, address?) {
    val p = Registrar.fromCell(contract.getData());
    val e = p.entries.get(key);
    if (e.isFound) {
        return (beginCell().storeSlice(e.loadValue()).endCell(), null);
    }
    val n = digit(key, 4);
    if ((p.seen & (1 << n)) == 0) {
        return (null, null);
    }
    return (null, child(p.binding!.load().book, n, 4).calculateAddress());
}

get fun get_binding(): (uint32, Cell<Binding>?) {
    val p = Registrar.fromCell(contract.getData());
    return (p.version, p.binding);
}

get fun lookup(key: uint256): int {
    val p = Registrar.fromCell(contract.getData());
    val e = p.entries.get(key);
    if (!e.isFound) {
        return -1;
    }
    return p.kind == 1 ? Lock.fromSlice(e.loadValue()).id : 2;
}
