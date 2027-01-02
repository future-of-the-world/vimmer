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

struct Grant {
    page: address
    reading: Reading
}

struct Reservation {
    id: uint256
    request: uint64
}

const QUERY = 1
const SAVE = 2
const RESERVE = 3
const RELEASE = 4
const RETRY = 5
const SAVE_NAME_CLAIM = 6
const REPLAY_NAME = 7

struct (0x434c414d) Ask {
    id: uint256
    key: uint256
    request: uint64
    until: uint32
    action: uint8
    grant: Cell<Grant>? = null
}

struct (0x43414e53) Ack {
    query: Cell<Ask>
    page: address
    value: cell?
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
const RECORDING_NAME = 7

// Work is shared across assigned prefixes, but each immutable root has
// its own birth LT. A missing prefix is never evidence about other pages.
// The stable account authorizes storage writes. A code upgrade must keep
// this layout, but cannot edit the facts on an existing page.
struct Registrar {
    bootstrap: address
    commissionedBy: uint32
    generations: map<uint8, uint64>
    kind: uint8
    prefixes: uint16
    binding: Cell<Binding>?
    budget: uint16
    version: uint32
    pending: map<uint256, Cell<Job>>
    reservations: map<uint256, Reservation>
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
fun receipt(drawing: Grant, name: Grant): cell {
    val dest = Pages {
        drawings: drawing.page,
        names: name.page,
    };
    val facts = RegistryFacts {
        collectionBalance: 0,
        // The v1 ledger uses 57 fixed cells including all 16 child
        // generations. The remaining grant is linear in committed claims.
        fixedCells: 64,
        drawing: drawing.reading,
        name: name.reading,
    };
    return Registration {
        destinations: dest,
        owner: null,
        facts: facts.toCell(),
    }.toCell();
}

fun sendName(c: Route, q: Ask) {
    createMessage({ dest: names(c, q.key), value: 0, bounce: BounceMode.NoBounce, body: q }).send(
        SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE,
    );
}

fun ask(c: Route, id: uint256, j: Job) {
    val action = j.phase == CANCELLING
        ? RELEASE
        : j.phase == RECORDING_NAME ? SAVE_NAME_CLAIM : RESERVE;
    sendName(
        c,
        Ask {
            id,
            key: j.key,
            request: j.request,
            until: j.until,
            action,
        },
    );
}

fun answer(dest: address, q: Ask, page: address, value: cell?) {
    createMessage({ dest, value: 0, bounce: BounceMode.NoBounce, body: Ack {
            query: q.toCell(),
            page,
            value,
        } }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun Registrar.generation(self, key: uint256): uint64 {
    val n = digit(key, 0);
    assert ((self.prefixes & (1 << n)) != 0) throw 413;
    val known = self.generations.get(n);
    return known.isFound ? known.loadValue() : 0;
}

fun access(p: Registrar, b: Binding, q: Ask, append: bool) {
    val key = p.kind == 0 ? q.id : q.key;
    val other = p.kind == 0 ? q.key : q.id;
    accessChild(
        b.book,
        0,
        p.generation(key),
        AccessClaim {
            key,
            counterpart: append ? other : null,
            request: q.request,
            context: q.toCell(),
        },
    );
}

fun owns(p: Registrar, q: Ask): bool {
    val e = p.reservations.get(q.key);
    if (!e.isFound) {
        return false;
    }
    val lock = e.loadValue();
    return lock.id == q.id && lock.request == q.request;
}

// Reservations exist only here. Cancellation can never reach a storage
// write. A lost append acknowledgement is recovered by reading the claim.
fun handleName(mutate p: Registrar, b: Binding, c: Route, sender: address, q: Ask) {
    assert (names(c, q.key) == contract.getAddress() && registrar(c, q.id) == sender) throw 413;
    if (q.action == REPLAY_NAME || q.action == SAVE_NAME_CLAIM) {
        access(p, b, q, q.action == SAVE_NAME_CLAIM && owns(p, q));
        return;
    }
    if (q.action == RELEASE) {
        assert (blockchain.now() >= q.until) throw 417;
        if (owns(p, q)) {
            p.reservations.delete(q.key);
            contract.setData(p.toCell());
        }
        answer(sender, q, contract.getAddress(), null);
        return;
    }
    assert (q.action == RESERVE) throw 413;
    if (
        blockchain.now() >= q.until - DELIVERY_WINDOW ||
        !p
            .reservations
            .addIfNotExists(
                q.key,
                Reservation {
                    id: q.id,
                    request: q.request,
                },
            )
    ) {
        answer(sender, q, contract.getAddress(), null);
        return;
    }
    contract.setData(p.toCell());
    if (p.generation(q.key) == 0) {
        answer(sender, q, contract.getAddress(), beginCell().endCell());
    } else {
        access(p, b, q, false);
    }
}

fun nameResult(mutate p: Registrar, c: Route, a: ClaimResult, q: Ask) {
    val dest = registrar(c, q.id);
    if (q.action == RESERVE) {
        assert (owns(p, q)) throw 417;
        if (a.record != null) {
            p.reservations.delete(q.key);
            contract.setData(p.toCell());
            answer(dest, q, a.page, null);
        } else {
            answer(dest, q, a.page, beginCell().endCell());
        }
        return;
    }
    assert (q.action == SAVE_NAME_CLAIM || q.action == REPLAY_NAME) throw 417;
    val record = a.record!.load();
    assert (record.counterpart == q.id && record.request == q.request) throw 417;
    if (q.action == SAVE_NAME_CLAIM && owns(p, q)) {
        p.reservations.delete(q.key);
        contract.setData(p.toCell());
    }
    answer(dest, q, a.page, record.reading.toCell());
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

// A lost Issued reply is rebuilt from the two immutable records. Neither
// the grants nor their original destinations have to stay in a job.
fun drawingResult(mutate p: Registrar, b: Binding, c: Route, a: ClaimResult, q: Ask) {
    if (q.action == RETRY) {
        if (a.record == null || a.record!.load().request != q.request) {
            notify(b.controller, q.id, q.request, null);
            return;
        }
        val s = a.record!.load();
        sendName(
            c,
            Ask {
                id: q.id,
                key: s.counterpart,
                request: q.request,
                until: q.until,
                action: REPLAY_NAME,
                grant: Grant {
                    page: a.page,
                    reading: s.reading,
                }.toCell(),
            },
        );
        return;
    }
    var j = p.pending.mustGet(q.id, 417).load();
    assert (j.request == q.request && j.key == q.key) throw 417;
    if (q.action == QUERY) {
        assert (j.phase == CHECK) throw 417;
        if (a.record != null) {
            finish(mutate p, b, q.id, j, null);
            return;
        }
        j.phase = NAMING;
        save(mutate p, q.id, j);
        ask(c, q.id, j);
        return;
    }
    val s = a.record!.load();
    assert (
        q.action == SAVE && j.phase == ARCHIVING && s.request == q.request && s.counterpart == j.key
    ) throw 417;
    finish(
        mutate p,
        b,
        q.id,
        j,
        receipt(
            Grant {
                page: a.page,
                reading: s.reading,
            },
            j.name!.load(),
        ),
    );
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
        val assigned = p.kind == 0 ? routes.issuers : routes.names;
        val me = contract.getAddress();
        assert (p.kind <= 1 && p.prefixes != 0) throw 413;
        var i = 0;
        repeat (16) {
            assert (
                (assigned.mustGet(i as uint8, 413) == me) == ((p.prefixes & (1 << i)) != 0)
            ) throw 413;
            i += 1;
        }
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

    if (op == 0x50414745) {
        val a = Opened.fromSlice(in.body);
        val q = a.query.load();
        verifyChild(b.book, 0, q.key, in.senderAddress);
        val prior = p.generation(q.key);
        assert (a.generation != 0 && (prior == 0 || prior == a.generation)) throw 417;
        if (prior == 0) {
            p.generations.set(digit(q.key, 0), a.generation);
            contract.setData(p.toCell());
        }
        accessChild(b.book, 0, a.generation, q);
        return;
    }
    if (op == 0x4c475341) {
        val a = ClaimResult.fromSlice(in.body);
        val request = a.query.load();
        verifyChild(b.book, 0, request.key, in.senderAddress);
        assert (p.generation(request.key) != 0) throw 417;
        val q = Ask.fromCell(request.context);
        if (p.kind == 1) {
            nameResult(mutate p, c, a, q);
        } else {
            drawingResult(mutate p, b, c, a, q);
        }
        return;
    }
    if (p.kind == 1) {
        handleName(mutate p, b, c, in.senderAddress, Ask.fromSlice(in.body));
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
        if (p.pending.exists(x.id)) {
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

        if (p.generation(x.id) != 0) {
            j.phase = CHECK;
            access(
                p,
                b,
                Ask {
                    id: x.id,
                    key: x.key,
                    request: x.request,
                    until: j.until,
                    action: QUERY,
                },
                false,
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
        assert (
            in.senderAddress == names(c, q.key) && registrar(c, q.id) == contract.getAddress()
        ) throw 413;
        if (q.action == REPLAY_NAME) {
            notify(
                b.controller,
                q.id,
                q.request,
                receipt(
                    q.grant!.load(),
                    Grant {
                        page: a.page,
                        reading: Reading.fromCell(a.value!),
                    },
                ),
            );
            return;
        }
        var j = p.pending.mustGet(q.id, 417).load();
        assert (j.request == q.request && j.key == q.key) throw 417;
        if (q.action == SAVE_NAME_CLAIM) {
            assert (j.phase == RECORDING_NAME) throw 417;
            j.name = Grant {
                page: a.page,
                reading: Reading.fromCell(a.value!),
            }.toCell();
            j.phase = ARCHIVING;
            save(mutate p, q.id, j);
            access(
                p,
                b,
                Ask {
                    id: q.id,
                    key: j.key,
                    request: j.request,
                    until: j.until,
                    action: SAVE,
                },
                true,
            );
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

        val e = p.pending.get(q.id);
        if (!e.isFound || e.loadValue().load().request != q.request) {
            if (p.generation(q.id) != 0) {
                access(
                    p,
                    b,
                    Ask {
                        id: q.id,
                        key: 0,
                        request: q.request,
                        until: q.due,
                        action: RETRY,
                    },
                    false,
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
            access(
                p,
                b,
                Ask {
                    id: q.id,
                    key: j.key,
                    request: j.request,
                    until: j.until,
                    action: SAVE,
                },
                true,
            );
            return;
        }
        if (j.phase == RECORDING_NAME) {
            ask(c, q.id, j);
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

    // Irreversible: after Commit, no timeout can turn this into a refund.
    j.phase = RECORDING_NAME;
    save(mutate p, q.id, j);
    ask(c, q.id, j);
}

get fun locate(key: uint256): (cell?, address?, uint64) {
    val p = Registrar.fromCell(contract.getData());
    assert (p.binding != null) throw 413;
    val generation = p.generation(key);
    if (generation == 0) {
        return (null, null, 0);
    }
    return (null, child(p.binding!.load().book, digit(key, 0), 0).calculateAddress(), generation);
}

get fun get_binding(): (uint32, Cell<Binding>?) {
    val p = Registrar.fromCell(contract.getData());
    return (p.version, p.binding);
}
