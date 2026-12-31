import "../messages"
import "../metadata"
import "drawing"
import "validation"
import "issuance"
import "registry"

// Keep 256 permanent page markers per directory key. An absent marker is
// the only proof that the corresponding page can be initialized.
const MAX_GROUPS = 8192
const MAX_ISSUANCES = 128
const DRAFT_BUDGET = 40000
const MAX_DRAFT_CELLS = 2560

struct Routing {
    initializer:cell
    page:cell
    originalTemplate:uint256
    groups:map<uint240,uint256>
    count:uint16
}
fun Routing.hasPage(self,path:uint248):bool {
    val entry = self.groups.get((path >> 8) as uint240);
    return entry.isFound && (entry.loadValue() & (1 << (path & 255))) != 0;
}
fun Routing.recordPage(mutate self,path:uint248) {
    val group = (path >> 8) as uint240;
    val entry = self.groups.get(group);
    var markers = 0;
    if (entry.isFound) { markers = entry.loadValue(); }
    else { self.count += 1; }
    self.groups.set(group,(markers | (1 << (path & 255))) as uint256);
}

struct Settings {
    admin:address
    successor:address?
    controller:address
    template:cell
    prefix:cell
    extension:cell
    routing:Cell<Routing>
}
struct Pending {
    issuance:uint64
    step:uint8
    width:uint8
    drawingWidth:uint8
    nameWidth:uint8
    controller:address
    request:uint64
    owner:address
    key:uint256
    until:uint32
    weight:uint16
    draft:Cell<Issue>?
    template:cell?
    nameReading:Cell<Reading>? = null
}
struct Grace {
    old:address
    deadline:uint32
    permits:map<uint64,uint256>
}
struct Registry {
    epoch:uint64
    grace:Cell<Grace>?
    settings:Cell<Settings>
    seq:uint64
    active:uint8
    reservedCells:uint16
    drawings:map<uint256,Cell<Pending>>
    names:map<uint256,uint256>
    draining:address?
    after:uint32
}

fun itemInit(routing:Routing,id:uint256):AutoDeployAddress {
    return {stateInit:{code:routing.initializer,data:Identity {collection:contract.getAddress(),id}.toCell()}};
}
fun pageInit(routing:Routing,path:uint248):AutoDeployAddress {
    return {stateInit:{code:routing.page,data:Page {
        collection:contract.getAddress(),path,count:0,entries:[]}.toCell()}};
}

fun targets(routing:Routing,drawingPath:uint248,receipt:Receipt,drawing:Reading,
            balance:coins,owner:address? = null):cell {
    val destinations = Pages {drawings:pageInit(routing,drawingPath).calculateAddress(),
        names:pageInit(routing,receipt.namePath).calculateAddress()};
    // Code plus StateInit; page data and its dictionary add 2 cells per entry.
    val (cells,_,_) = routing.page.calculateSizeStrict(256);
    val facts = RegistryFacts {collectionBalance:balance,fixedCells:cells+1,drawing,name:receipt.nameReading};
    return Registration {destinations,owner,facts:facts.toCell()}.toCell();
}

fun notify(controller:address,request:uint64,id:uint256,pages:cell?) {
    createMessage({dest:controller,value:0,bounce:BounceMode.NoBounce,
        body:Issued {request,id,pages}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun finish(mutate r:Registry,id:uint256,p:Pending,pages:cell? = null) {
    r.drawings.delete(id);
    r.names.delete(p.key);
    r.active -= 1;
    r.reservedCells -= p.weight;
    contract.setData(r.toCell());
    notify(p.controller,p.request,id,pages);
}

fun access(routing:Routing,cursor:Cursor,key:uint256,value:cell?) {
    val path = pathFor(key,byName(cursor.step),cursor.width);
    val dest = pageInit(routing,path);
    val initialize = !routing.hasPage(path);
    val body = Access {cursor,key,initialize,value};
    if (initialize) {
        assert (value != null) throw 417;
        createMessage({dest,value:0,bounce:BounceMode.RichBounceOnlyRootCell,body})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
    } else {
        createMessage({dest:dest.calculateAddress(),value:0,bounce:BounceMode.RichBounceOnlyRootCell,body})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
    }
}

fun stored(p:Pending,id:uint256):cell {
    if (p.step == SAVE_NAME) { return beginCell().storeUint(id,256).endCell(); }
    return Receipt {nameReading:p.nameReading!.load(),controller:p.controller,request:p.request,issuance:p.issuance,
        namePath:pathFor(p.key,true,p.nameWidth)}.toCell();
}

// Hold both identities in the Collection until both permanent writes
// acknowledge. A page is only queried before installation, never modified.
// After installation every remaining step is idempotent and forward-only.
fun advance(mutate r:Registry,id:uint256,mutate p:Pending,incoming:coins) {
    val routing = r.settings.load().routing.load();
    while (p.step < INSTALLING) {
        val name = p.step == CHECK_NAME;
        val key = name ? p.key : id;
        if (routing.hasPage(pathFor(key,name,p.width))) { break; }
        if (name) { p.nameWidth = p.width; }
        else { p.drawingWidth = p.width; }
        p.step += 1;
        p.width = FIRST_BITS;
    }
    if (p.step == INSTALLING) {
        val draft = p.draft!.load();
        // The template is pinned at admission. Count code and the account
        // StateInit root in addition to the Validator's data measurement.
        val (codeCells,_,_) = p.template!.calculateSizeStrict(256);
        val funding = draft.unit * (codeCells + draft.dataCells + 1);
        // An installation cannot start after the first delivery window.
        // Its own message can therefore never install after p.until.
        if (blockchain.now() >= p.until-DELIVERY_WINDOW || incoming < funding + grams("0.05")) {
            finish(mutate r,id,p);
            return;
        }
        val template = p.template!;
        p.draft = null;
        p.template = null;
        r.drawings.set(id,p.toCell());
        contract.setData(r.toCell());
        createMessage({dest:itemInit(routing,id),value:0,bounce:BounceMode.RichBounceOnlyRootCell,
            body:Activate {issuance:p.issuance,id,owner:p.owner,funding,
                template,artwork:draft.artwork,content:draft.content}})
            .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE | SEND_MODE_BOUNCE_ON_ACTION_FAIL);
        return;
    }
    r.drawings.set(id,p.toCell());
    contract.setData(r.toCell());
    val cursor = Cursor {id,issuance:p.issuance,step:p.step,width:p.width};
    access(routing,cursor,byName(p.step) ? p.key : id,p.step < INSTALLING ? null : stored(p,id));
}

fun onBouncedMessage(in:InMessageBounced) {
    if (in.bouncedBody.preloadUint(32) != 0xfffffffe) { return; }
    var body = RichBounceBody.fromSlice(in.bouncedBody).originalBody.beginParse();
    val op = body.loadUint(32);
    var r = Registry.fromCell(contract.getData());
    val routing = r.settings.load().routing.load();
    if (op == 0x494e5354) {
        val issuance = body.loadUint(64);
        val id = body.loadUint(256);
        assert (itemInit(routing,id).calculateAddress() == in.senderAddress) throw 413;
        val pending = r.drawings.get(id);
        if (!pending.isFound || pending.loadValue().load().issuance != issuance) {
            // A late activation bounced after a confirmed absence.
            returnMessageFunds(body.loadAddress());
            return;
        }
        val p = pending.loadValue().load();
        assert (p.step == INSTALLING) throw 413;
        finish(mutate r,id,p);
    } else if (op == 0x50414745) {
        val cursor = Cursor.fromSlice(body,{assertEndAfterReading:false});
        if (cursor.step == REPLAY || cursor.step == RECONCILE) { return; }
        val p = r.drawings.mustGet(cursor.id,417).load();
        val name = byName(p.step);
        val path = pathFor(name ? p.key : cursor.id,name,p.width);
        assert (p.issuance == cursor.issuance && p.step == cursor.step && p.width == cursor.width &&
            in.senderAddress == pageInit(routing,path).calculateAddress()) throw 413;
        if (p.step < INSTALLING) { finish(mutate r,cursor.id,p); }
        else { returnMessageFunds(p.owner); }
    }
}

// A missing acknowledged page is an error, never a negative answer. A
// missing directory path means no permanent entry was ever committed there.
fun reconcile(routing:Routing,controller:address,request:uint64,id:uint256,width:uint8) {
    if (!routing.hasPage(pathFor(id,false,width))) {
        notify(controller,request,id,null);
        return;
    }
    access(routing,Cursor {id,issuance:request,step:RECONCILE,width,requester:controller},id,null);
}

fun onInternalMessage(in:InMessage) {
    var r = Registry.fromCell(contract.getData());
    var settings = r.settings.load();
    if (in.body.isEmpty()) { return; }
    var routing = settings.routing.load();
    val op = in.body.preloadUint(32);
    if (op == 0x49534654) {
        val report = ReportIssue.fromSlice(in.body);
        val msg = report.issue.load();
        assert (msg.request == report.request && msg.id == report.id && msg.owner == report.owner) throw 413;
        // A submission without a commitment may only use the deployment template.
        val expected = report.template ?? routing.originalTemplate;
        assert (settings.template.hash() == expected) throw 416;
        assert (blockchain.now() < in.createdAt + DELIVERY_WINDOW) throw 417;
        if (in.senderAddress != settings.controller) {
            assert (r.grace != null) throw 413;
            var grace = r.grace!.load();
            assert (in.senderAddress == grace.old && blockchain.now() < grace.deadline) throw 413;
            val art = Submission {id:msg.id,content:msg.content}.toCell();
            val raw = Draft {handle:Artwork.fromCell(msg.artwork).name,art};
            val draft:cell = report.template != null ? BoundDraft {template:expected,draft:raw}.toCell() as cell : raw.toCell() as cell;
            val permit = Permit {owner:msg.owner,unit:msg.unit,draft};
            assert (grace.permits.mustGet(msg.request,413) == permit.toCell().hash()) throw 413;
            grace.permits.delete(msg.request);
            r.grace = grace.permits.isEmpty() ? null : grace.toCell();
        }
        assert (!r.drawings.exists(msg.id) && !r.names.exists(msg.key)) throw 411;
        assert (msg.unit > 0 && msg.dataCells > 0 && in.valueCoins >= ACTION_ALLOWANCE) throw 412;
        // Reserve both possible new groups. At most 16,383 dictionary cells
        // plus 40,000 draft cells leave room for locks, code and handover.
        assert (r.active < MAX_ISSUANCES && routing.count + 2*r.active + 2 <= MAX_GROUPS) throw 412;
        // Count the actual validated bundle, never the caller's dataCells field.
        val (weight,_,_,fits) = report.issue.calculateSize(MAX_DRAFT_CELLS);
        assert (fits && r.reservedCells + weight! <= DRAFT_BUDGET) throw 412;
        r.reservedCells += weight!;
        // A later admission can wake the draining issuer even when Pricing
        // skips replenishment. Fund the pulse from the Collection, not the
        // new request's forwarding budget. Silence never causes a retry loop.
        if (r.after != 0 && blockchain.now() >= r.after && in.senderAddress == settings.controller &&
                contract.getOriginalBalance()-in.valueCoins >= grams("0.005")) {
            r.after = 0;
            createMessage({dest:r.draining!,value:grams("0.003"),bounce:BounceMode.NoBounce,
                body:Pulse {epoch:r.epoch}}).send(0);
        }
        r.seq += 1;
        r.active += 1;
        r.names.set(msg.key,msg.id);
        var p = Pending {issuance:r.seq,step:CHECK_DRAWING,width:FIRST_BITS,
            drawingWidth:FIRST_BITS,nameWidth:FIRST_BITS,controller:in.senderAddress,
            request:msg.request,owner:msg.owner,key:msg.key,until:in.createdAt+2*DELIVERY_WINDOW,
            weight:weight! as uint16,draft:report.issue,template:settings.template};
        advance(mutate r,msg.id,mutate p,in.valueCoins);
        return;
    }
    if (op == 0x50414744) {
        val msg = Result.fromSlice(in.body);
        val cursor = msg.cursor;
        val path = pathFor(msg.key,byName(cursor.step),cursor.width);
        assert (in.senderAddress == pageInit(routing,path).calculateAddress()) throw 413;
        val id = cursor.id;
        val balance = max(0,contract.getOriginalBalance()-in.valueCoins);
        if (cursor.step == RECONCILE) {
            assert (msg.key == id) throw 413;
            val requester = cursor.requester!;
            if (msg.value == null && msg.full) {
                reconcile(routing,requester,cursor.issuance,id,cursor.width+4);
                return;
            }
            var pages:cell? = null;
            if (msg.value != null) {
                val receipt = Receipt.fromCell(msg.value!);
                if (receipt.controller == requester && receipt.request == cursor.issuance) {
                    pages = targets(routing,path,receipt,msg.reading!.load(),balance);
                }
            }
            notify(requester,cursor.issuance,id,pages);
            return;
        }
        if (cursor.step == REPLAY) {
            assert (msg.key == id) throw 413;
            if (msg.value == null && msg.full) {
                access(routing,Cursor {id,issuance:0,step:REPLAY,width:cursor.width+4},id,null);
            } else {
                val receipt = Receipt.fromCell(msg.value!);
                notify(receipt.controller,receipt.request,id,targets(routing,path,receipt,msg.reading!.load(),balance));
            }
            return;
        }
        var p = r.drawings.mustGet(id,417).load();
        assert (cursor.issuance == p.issuance && cursor.step == p.step && cursor.width == p.width &&
            msg.key == (byName(p.step) ? p.key : id)) throw 413;
        if (p.step < INSTALLING) {
            if (msg.value != null) {
                finish(mutate r,id,p);
                return;
            }
            if (msg.full) { p.width += 4; }
            else {
                if (p.step == CHECK_NAME) { p.nameWidth = p.width; }
                else { p.drawingWidth = p.width; }
                p.step += 1;
                p.width = FIRST_BITS;
            }
        } else {
            routing.recordPage(path);
            settings.routing = routing.toCell();
            r.settings = settings.toCell();
            if (msg.value == null) {
                // A concurrent write took the final slot after the probe.
                assert (msg.full) throw 417;
                p.width += 4;
            } else {
                assert (msg.value!.hash() == stored(p,id).hash()) throw 413;
                if (p.step == SAVE_DRAWING) {
                    val receipt = Receipt.fromCell(msg.value!);
                    finish(mutate r,id,p,targets(routing,path,receipt,msg.reading!.load(),balance,p.owner));
                    return;
                }
                p.nameWidth = p.width;
                p.nameReading = msg.reading;
                p.step = SAVE_DRAWING;
                p.width = p.drawingWidth;
            }
        }
        advance(mutate r,id,mutate p,in.valueCoins);
        return;
    }
    if (op == 0x53454144) {
        val msg = Sealed.fromSlice(in.body);
        assert (in.senderAddress == itemInit(routing,msg.id).calculateAddress()) throw 413;
        var p = r.drawings.mustGet(msg.id,417).load();
        assert (p.issuance == msg.issuance && p.step == INSTALLING) throw 413;
        p.step = SAVE_NAME;
        p.width = p.nameWidth;
        advance(mutate r,msg.id,mutate p,in.valueCoins);
        return;
    }
    if (op == 0x4d4f5245) {
        val msg = More.fromSlice(in.body);
        assert (msg.epoch == r.epoch && r.draining != null && in.senderAddress == r.draining!) throw 413;
        r.after = blockchain.now();
        contract.setData(r.toCell());
        return;
    }
    if (op == 0x4e534541) {
        val msg = Uninstalled.fromSlice(in.body);
        assert (in.senderAddress == itemInit(routing,msg.id).calculateAddress()) throw 413;
        val pending = r.drawings.get(msg.id);
        if (!pending.isFound || pending.loadValue().load().issuance != msg.issuance) {
            if (msg.expiredOwner != null) { returnMessageFunds(msg.expiredOwner!); }
            return;
        }
        val p = pending.loadValue().load();
        // An expired Activate is a definitive refusal of the sole install
        // message. A probe alone is conclusive only after both windows.
        assert (p.step == INSTALLING && (msg.observed >= p.until ||
            (msg.expiredOwner != null && msg.expiredOwner! == p.owner))) throw 413;
        finish(mutate r,msg.id,p);
        return;
    }
    if (op == 0x5245434e) {
        val msg = Reconcile.fromSlice(in.body);
        assert (blockchain.now() >= msg.due) throw 417;
        val entry = r.drawings.get(msg.id);
        if (entry.isFound) {
            var p = entry.loadValue().load();
            if (p.controller == in.senderAddress && p.request == msg.request) {
                assert (blockchain.now() >= p.until) throw 417;
                if (p.step < INSTALLING) {
                    // Still probing: no activation was dispatched.
                    finish(mutate r,msg.id,p);
                } else if (p.step == INSTALLING) {
                    createMessage({dest:itemInit(routing,msg.id),value:0,bounce:BounceMode.RichBounceOnlyRootCell,
                        body:Seal {issuance:p.issuance,id:msg.id}})
                        .send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
                } else {
                    advance(mutate r,msg.id,mutate p,in.valueCoins);
                }
                return;
            }
        }
        // There may be another pending or successful claim for this same
        // drawing. Only the exact controller/request pair can settle it.
        reconcile(routing,in.senderAddress,msg.request,msg.id,FIRST_BITS);
        return;
    }
    if (op == 0x52534d45) {
        val id = Resume.fromSlice(in.body).id;
        assert (in.valueCoins >= ACTION_ALLOWANCE) throw 412;
        val pending = r.drawings.get(id);
        if (!pending.isFound) {
            access(routing,Cursor {id,issuance:0,step:REPLAY,width:FIRST_BITS},id,null);
        } else {
            var p = pending.loadValue().load();
            assert (in.senderAddress == p.owner) throw 413;
            if (p.step == INSTALLING) {
                createMessage({dest:itemInit(routing,id).calculateAddress(),value:0,bounce:BounceMode.Only256BitsOfBody,
                    body:Seal {issuance:p.issuance,id}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
            } else { advance(mutate r,id,mutate p,in.valueCoins); }
        }
        return;
    }
    if (op == 0x41444d21) {
        assert (settings.successor != null && settings.successor! == in.senderAddress) throw 413;
        settings.admin = in.senderAddress;
        settings.successor = null;
    } else {
        assert (in.senderAddress == settings.admin) throw 413;
        if (op == 0x47524345) {
            val h = Handover.fromSlice(in.body);
            assert (h.epoch == r.epoch && h.from == settings.controller && h.from != h.to &&
                h.to != contract.getAddress() && h.to.getWorkchain() == 0) throw 416;
            assert (h.deadline > blockchain.now() && h.deadline <= blockchain.now()+3600) throw 416;
            // A reversal reactivates the previous issuer. Don't evict an
            // unrelated draining generation to make room for a third one.
            assert (r.grace == null || r.grace!.load().deadline <= blockchain.now() ||
                r.grace!.load().old == h.to) throw 416;
            val (_,_,_,fits) = h.toCell().calculateSize(512);
            assert (fits) throw 412;
            r.epoch += 1;
            r.grace = h.permits.isEmpty() ? null :
                Grace {old:h.from,deadline:h.deadline,permits:h.permits}.toCell();
            r.draining = h.permits.isEmpty() ? null : h.from;
            r.after = h.permits.isEmpty() ? 0 : h.deadline+2*DELIVERY_WINDOW;
            settings.controller = h.to;
        } else if (op == 0x4354524c) {
            // Immediate authorization is also the emergency revocation path.
            r.epoch += 1;
            r.grace = null;
            r.draining = null;
            r.after = 0;
            settings.controller = Authorize.fromSlice(in.body).controller;
            assert (settings.controller != contract.getAddress() && settings.controller.getWorkchain() == 0) throw 416;
        } else if (op == 0x544d5032) {
            settings.template = SetItemTemplate.fromSlice(in.body).code;
            // Each in-flight request pins its own template until activation.
            val (_,_,_,fits) = settings.template.calculateSize(256);
            assert (fits) throw 412;
        } else if (op == 0x41444d2b) {
            val next = NominateAdmin.fromSlice(in.body).successor;
            assert (next.getWorkchain() == 0 && next != contract.getAddress() && next != settings.admin) throw 416;
            settings.successor = next;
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

get fun get_handover():(int,int,int) {
    val r = Registry.fromCell(contract.getData());
    return (r.epoch,r.grace == null ? 0 : r.grace!.load().deadline as int,blockchain.now());
}
get fun get_registry_code():(int,int,int) {
    val routing = Registry.fromCell(contract.getData()).settings.load().routing.load();
    return (routing.initializer.hash(),routing.page.hash(),routing.originalTemplate);
}
get fun get_mint_controller(): address { return Registry.fromCell(contract.getData()).settings.load().controller; }
get fun get_admin(): address { return Registry.fromCell(contract.getData()).settings.load().admin; }
get fun get_item_cells():int {
    val (cells,_,_) = Registry.fromCell(contract.getData()).settings.load().template.calculateSizeStrict(256);
    return cells;
}
get fun get_item_template(): cell { return Registry.fromCell(contract.getData()).settings.load().template; }
// Pending locks are local. Clients follow only paths that have actually
// acknowledged a permanent write. Missing RPC data is never an empty page.
get fun get_registry(key:uint256,name:bool,width:int):(int,bool,address) {
    val r = Registry.fromCell(contract.getData());
    val routing = r.settings.load().routing.load();
    val path = pathFor(key,name,width);
    var pending = -1;
    if (name) {
        val entry = r.names.get(key);
        if (entry.isFound) { pending = entry.loadValue(); }
    } else if (r.drawings.exists(key)) { pending = 1; }
    return (pending,routing.hasPage(path),pageInit(routing,path).calculateAddress());
}
get fun get_nft_address_by_index(index:uint256):address {
    return itemInit(Registry.fromCell(contract.getData()).settings.load().routing.load(),index).calculateAddress();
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
