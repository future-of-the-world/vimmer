import "../messages"
import "../metadata"
import "types"
import "issuance"

struct Settings {
    admin: address
    successor: address?
    controller: address
    template: cell
    prefix: cell
    extension: cell
}
struct Record {
    item: address
    issuance: uint64
    minted: bool
    origin: Cell<Origin>
}
struct Origin {
    controller: address
    request: uint64
    owner: address
    key: uint256
    expires: uint32
}
struct Registry {
    settings: Cell<Settings>
    seq: uint64
    drawings: map<uint256, Cell<Record>>
    names: map<uint256, uint256>
    pending: map<uint64, uint256>
}

fun finish(mutate r: Registry, id: uint256, mutate record: Record, success: bool) {
    val origin = record.origin.load();
    if (!record.minted) {
        r.pending.delete(record.issuance);
        if (success) {
            record.minted = true;
            r.drawings.set(id,record.toCell());
        } else {
            r.names.delete(origin.key);
            r.drawings.delete(id);
        }
        contract.setData(r.toCell());
    }
    createMessage({dest:origin.controller, value:0, bounce:BounceMode.NoBounce,
        body:Issued {request:origin.request,id,success}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun onBouncedMessage(in: InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.loadUint(32);
    if (op != 0x50414745 && op != 0x494e5354) { return; }
    val issuance = body.loadUint(64);
    var r = Registry.fromCell(contract.getData());
    val id = r.pending.mustGet(issuance,417);
    var record = r.drawings.mustGet(id).load();
    assert (record.item == in.senderAddress && record.issuance == issuance) throw 413;
    finish(mutate r,id,mutate record,false);
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var r = Registry.fromCell(contract.getData());
    var settings = r.settings.load();
    val op = in.body.preloadUint(32);
    if (op == 0x49535355) {
        assert (in.senderAddress == settings.controller) throw 413;
        val msg = Issue.fromSlice(in.body);
        assert (!r.drawings.exists(msg.id) && !r.names.exists(msg.key)) throw 411;
        assert (msg.funding >= grams("0.05") && in.valueCoins >= msg.funding + grams("0.05")) throw 412;
        r.seq += 1;
        val init: AutoDeployAddress = {stateInit:{code:settings.template,data:Drawing {
            collection:contract.getAddress(), id:msg.id, issuance:r.seq, owner:msg.owner,
            active:false, artwork:msg.artwork, chunks:[], count:0, received:0}.toCell()}};
        val origin = Origin {controller:in.senderAddress, request:msg.request, owner:msg.owner,
            key:msg.key, expires:blockchain.now()+3600};
        r.drawings.set(msg.id,Record {item:init.calculateAddress(), issuance:r.seq,
            minted:false,origin:origin.toCell()}.toCell());
        r.names.set(msg.key,msg.id);
        r.pending.set(r.seq,msg.id);
        contract.setData(r.toCell());
        reserveGramsOnBalance(grams("0.01"), RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        if (msg.complete) {
            createMessage({dest:init,value:msg.funding,bounce:BounceMode.RichBounceOnlyRootCell,
                body:Install {issuance:r.seq,pages:msg.first}}).send(SEND_MODE_PAY_FEES_SEPARATELY | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        } else {
            createMessage({dest:init,value:msg.funding,bounce:BounceMode.RichBounceOnlyRootCell,
                body:Upload {issuance:r.seq,index:0,chunk:msg.first}}).send(SEND_MODE_PAY_FEES_SEPARATELY | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        }
        change(msg.owner);
        return;
    }
    if (op == 0x53454144 || op == 0x564f4944) {
        var body = in.body;
        body.skipBits(32);
        val issuance = body.loadUint(64);
        val id = body.loadUint(256);
        body.assertEnd();
        var record = r.drawings.mustGet(id,417).load();
        assert (record.item == in.senderAddress && record.issuance == issuance) throw 413;
        assert (!record.minted || op == 0x53454144) throw 417;
        finish(mutate r,id,mutate record,op == 0x53454144);
        return;
    }
    if (op == 0x52534d45) {
        val id = Resume.fromSlice(in.body).id;
        var record = r.drawings.mustGet(id,417).load();
        val origin = record.origin.load();
        assert (in.valueCoins >= ACTION_ALLOWANCE) throw 412;
        if (record.minted) {
            finish(mutate r,id,mutate record,true);
        } else if (blockchain.now() >= origin.expires) {
            // A sealed item replies Sealed, never Aborted, even after expiry.
            createMessage({dest:record.item,value:0,bounce:BounceMode.NoBounce,
                body:Abort {issuance:record.issuance,id}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        } else {
            assert (in.senderAddress == origin.owner) throw 413;
            createMessage({dest:record.item,value:0,bounce:BounceMode.Only256BitsOfBody,
                body:Seal {issuance:record.issuance,id}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        }
        return;
    }
    if (op == 0x41444d21) {
        assert (settings.successor != null && settings.successor! == in.senderAddress) throw 413;
        settings.admin = in.senderAddress;
        settings.successor = null;
    } else {
        assert (in.senderAddress == settings.admin) throw 413;
        if (op == 0x4354524c) {
            settings.controller = Authorize.fromSlice(in.body).controller;
            assert (settings.controller != contract.getAddress() && settings.controller.getWorkchain() == 0) throw 416;
        } else if (op == 0x544d5032) {
            settings.template = SetItemTemplate.fromSlice(in.body).code;
        } else if (op == 0x41444d2b) {
            settings.successor = NominateAdmin.fromSlice(in.body).successor;
        } else {
            assert (op == 0x55524c21) throw 414;
            val msg = Preview.fromSlice(in.body);
            val prefix = msg.prefix.beginParse();
            val suffix = msg.extension.beginParse();
            assert (prefix.remainingRefsCount() == 0 && suffix.remainingRefsCount() == 0 &&
                prefix.remainingBitsCount() % 8 == 0 && suffix.remainingBitsCount() % 8 == 0 &&
                prefix.remainingBitsCount() + suffix.remainingBitsCount() <= 62*8 &&
                prefix.preloadUint(64) == 0x68747470733a2f2f) throw 416;
            settings.prefix = msg.prefix;
            settings.extension = msg.extension;
        }
    }
    r.settings = settings.toCell();
    contract.setData(r.toCell());
    returnMessageFunds(in.senderAddress);
}

get fun get_mint_controller(): address { return Registry.fromCell(contract.getData()).settings.load().controller; }
get fun get_admin(): address { return Registry.fromCell(contract.getData()).settings.load().admin; }
get fun get_item_template(): cell { return Registry.fromCell(contract.getData()).settings.load().template; }
get fun resolve_name(key:uint256): int {
    val entry = Registry.fromCell(contract.getData()).names.get(key);
    return entry.isFound ? entry.loadValue() as int : -1;
}
get fun claim_status(id:uint256): int {
    val entry = Registry.fromCell(contract.getData()).drawings.get(id);
    return !entry.isFound ? 0 : entry.loadValue().load().minted ? 2 : 1;
}
get fun get_issuance(id:uint256): int { return Registry.fromCell(contract.getData()).drawings.mustGet(id).load().issuance; }
get fun get_nft_address_by_index(index:uint256): address {
    return Registry.fromCell(contract.getData()).drawings.mustGet(index).load().item;
}
get fun get_collection_data(): (int,cell,any_address) { return (-1,collectionMetadata(),createAddressNone()); }
get fun get_nft_content(index:uint256, individualContent:cell): cell {
    val settings = Registry.fromCell(contract.getData()).settings.load();
    var image = beginCell().storeUint(0,8).storeSlice(settings.prefix.beginParse());
    var shift = 256;
    repeat (64) {
        shift -= 4;
        val digit = (index >> shift) & 15;
        image.storeUint(digit + (digit < 10 ? 48 : 87),8);
    }
    image.storeSlice(settings.extension.beginParse());
    var fields: map<uint256,cell> = [];
    fields.set("name".sha256(),snakeText(individualContent.beginParse()));
    fields.set("description".sha256(),snakeText("An on-chain VimmerAssembly drawing.".literalSlice()));
    fields.set("image".sha256(),image.endCell());
    return OnchainContent {fields}.toCell();
}
