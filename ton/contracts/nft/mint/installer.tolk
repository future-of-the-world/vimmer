import "drawing"
import "registry"
// The registrar can abandon an unseen activation after its deadline.
// Once Ready is accepted only a successful Commit can release escrow.
import "routing"

struct Waiting {
    identity: ItemIdentity
    draft: Cell<Activate>
}

struct (0x50524550) Ready {
    issuance: uint64
    id: uint256
}

struct (0x434d4954) Commit {
    issuance: uint64
    id: uint256
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) {
        return;
    }
    val data = contract.getData();
    val op = in.body.preloadUint(32);
    if (data.beginParse().remainingRefsCount() > 0) {
        val w = Waiting.fromCell(data);
        val x = w.draft.load();
        assert (in.senderAddress == w.identity.registrar) throw 413;
        if (op == 0x5345414c) {
            val q = Seal.fromSlice(in.body);
            assert (q.issuance == x.issuance && q.id == x.id) throw 417;
            createMessage({
                dest: in.senderAddress,
                value: 0,
                bounce: BounceMode.NoBounce,
                body: Ready {
                    issuance: x.issuance,
                    id: x.id,
                },
            }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
            return;
        }
        val q = Commit.fromSlice(in.body);
        assert (q.id == x.id && q.issuance == x.issuance) throw 417;
        contract.setData(
            Drawing {
                collection: w.identity.root,
                id: x.id,
                issuance: x.issuance,
                owner: x.owner,
                artwork: x.artwork,
                content: x.content,
            }.toCell(),
        );
        contract.setCodePostponed(x.template);
        createMessage({
            dest: in.senderAddress,
            value: 0,
            bounce: BounceMode.NoBounce,
            body: Sealed {
                issuance: x.issuance,
                id: x.id,
            },
        }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    val identity = ItemIdentity.fromCell(data);
    assert (in.senderAddress == identity.registrar) throw 413;
    if (op == 0x5345414c) {
        val q = Seal.fromSlice(in.body);
        assert (q.id == identity.id) throw 413;
        createMessage({
            dest: in.senderAddress,
            value: 0,
            bounce: BounceMode.NoBounce,
            body: Uninstalled {
                issuance: q.issuance,
                id: q.id,
                observed: blockchain.now(),
                expiredOwner: null,
            },
        }).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    val x = Activate.fromSlice(in.body);
    assert (blockchain.now() < in.createdAt + DELIVERY_WINDOW && identity.id == x.id) throw 417;
    assert (x.content.hash() == Artwork.fromCell(x.artwork).commitment) throw 410;
    assert (x.funding > 0 && in.valueCoins >= x.funding + grams("0.01")) throw 412;
    contract.setData(
        Waiting {
            identity,
            draft: x.toCell(),
        }.toCell(),
    );
    reserveGramsOnBalance(x.funding, RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
    createMessage({
        dest: in.senderAddress,
        value: 0,
        bounce: BounceMode.NoBounce,
        body: Ready {
            issuance: x.issuance,
            id: x.id,
        },
    }).send(SEND_MODE_CARRY_ALL_BALANCE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
}
