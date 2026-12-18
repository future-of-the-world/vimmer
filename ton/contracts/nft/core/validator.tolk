import "bytes"
import "@stdlib/gas-payments"
import "../messages"
import "../validation-messages"
import "../validator"
import "../names"
import "types"
import "issuance"
import "validation"
import "scan"

struct Bundle {
    size:uint32
    count:uint16
    pages:map<uint16,cell>
}
struct Prefix {
    expires:uint32
    data:Cell<Bundle>
}
struct Ticket {
    issuer:address
    seq:uint64
    payer:address
    id:uint256
    name:cell
}
struct Job {
    ticket:Cell<Ticket>
    bundle:Cell<Bundle>
    scan:Cell<CanvasScan>
}
struct Service {
    release:uint32
    seq:uint64
    uploads:map<uint256,Cell<Prefix>>
    jobs:map<uint64,Cell<Job>>
}

fun uploadKey(issuer:address,payer:address,id:uint256):uint256 {
    return beginCell().storeAddress(issuer).storeAddress(payer).storeUint(id,256).endCell().hash();
}

// Each wallet message carries at most two pages, under the external BOC
// limit including signatures, references and wallet instructions.
fun Bundle.append(mutate self, parts:cell, final:bool) {
    var s = parts.beginParse();
    val count = s.remainingRefsCount();
    assert (count >= 1 && count <= 2 && s.remainingBitsCount() == 0) throw BAD_VMA;
    repeat (count) {
        val page = s.loadRef();
        val n = partLength(page);
        assert (n == PAGE_BYTES || (n < PAGE_BYTES && final && s.remainingRefsCount() == 0)) throw BAD_VMA;
        self.size += n;
        assert (self.size <= CANVAS_BYTES) throw BAD_VMA;
        self.pages.set(self.count,page);
        self.count += 1;
    }
}

fun answer(dest:address,seq:uint64,payer:address,error:int,issue:cell?) {
    createMessage({dest,value:0,bounce:BounceMode.NoBounce,
        body:Decision {seq,payer,code:error as uint32,issue}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
}

fun validate(mutate service:Service,ticket:Ticket,data:Bundle,mutate scan:CanvasScan,budget:coins) {
    assert (budget >= grams("0.09")) throw 412;
    if (!scan.advance(data.pages,data.count)) {
        // Keep the growing geometry dictionaries in state. Only the job
        // number crosses the network per batch, never the full VMA or maps.
        service.seq += 1;
        service.jobs.set(service.seq,Job {ticket:ticket.toCell(),bundle:data.toCell(),scan:scan.toCell()}.toCell());
        contract.setData(service.toCell());
        createMessage({dest:contract.getAddress(),value:0,bounce:BounceMode.NoBounce,
            body:ContinueScan {job:service.seq}}).send(SEND_MODE_CARRY_ALL_REMAINING_MESSAGE_VALUE);
        return;
    }
    val cells = (data.size+126)/127;
    val funding = grams("0.08") + cells*grams("0.001");
    assert (budget >= funding + grams("0.09") + cells*grams("0.0005")) throw 412;
    val art = Artwork {name:ticket.name,size:data.size,pages:data.count,commitment:commitment(data.pages)};
    val issue = Issue {request:ticket.seq,id:ticket.id,owner:ticket.payer,
        key:canonicalHandle(ticket.name).hash(),funding,artwork:art.toCell(),
        first:beginCell().storeDict(data.pages.toLowLevelDict()).endCell(),complete:true};
    answer(ticket.issuer,ticket.seq,ticket.payer,0,issue.toCell());
}

fun onInternalMessage(in: InMessage) {
    if (in.body.isEmpty()) { return; }
    var service = Service.fromCell(contract.getData());
    val op = in.body.preloadUint(32);
    if (op == 0x53544745) {
        val msg = Stage.fromSlice(in.body);
        val key = uploadKey(msg.controller,in.senderAddress,msg.id);
        var data = Bundle {size:0,count:0,pages:[]};
        if (msg.index != 0) {
            val prefix = service.uploads.mustGet(key,417).load();
            assert (prefix.expires > blockchain.now()) throw 417;
            data = prefix.data.load();
        }
        assert (msg.index == data.count && in.valueCoins >= grams("0.10")) throw 416;
        data.append(msg.parts,false);
        service.uploads.set(key,Prefix {expires:blockchain.now()+3600,data:data.toCell()}.toCell());
        contract.setData(service.toCell());
        reserveGramsOnBalance(grams("0.025"),RESERVE_MODE_INCREASE_BY_ORIGINAL_BALANCE);
        change(in.senderAddress);
        return;
    }
    if (op == 0x434c454e) {
        val key = Discard.fromSlice(in.body).key;
        assert (service.uploads.mustGet(key,417).load().expires <= blockchain.now()) throw 417;
        service.uploads.delete(key);
        contract.setData(service.toCell());
        returnMessageFunds(in.senderAddress);
        return;
    }
    if (op == 0x5343414e) {
        assert (in.senderAddress == contract.getAddress()) throw 413;
        val n = ContinueScan.fromSlice(in.body).job;
        val job = service.jobs.mustGet(n,417).load();
        service.jobs.delete(n);
        contract.setData(service.toCell());
        val ticket = job.ticket.load();
        var scan = job.scan.load();
        try { validate(mutate service,ticket,job.bundle.load(),mutate scan,in.valueCoins); }
        catch (error) { answer(ticket.issuer,ticket.seq,ticket.payer,error,null); }
        return;
    }
    val check = Check.fromSlice(in.body);
    try {
        val mint = Draft.fromCell(check.art);
        canonicalHandle(mint.handle);
        val msg = Submission.fromCell(mint.art);
        var data = Bundle {size:0,count:0,pages:[]};
        if (msg.prefix > 0) {
            val key = uploadKey(in.senderAddress,check.payer,msg.id);
            val prefix = service.uploads.mustGet(key,417).load();
            assert (prefix.expires > blockchain.now()) throw 417;
            data = prefix.data.load();
            assert (data.count == msg.prefix) throw 417;
            service.uploads.delete(key);
            contract.setData(service.toCell());
        }
        data.append(msg.parts,true);
        // Four minimal unsigned 32-bit varints per stroke, at most five bytes each.
        assert (data.size <= 4 + 20*CANVAS_STROKES) throw BAD_VMA;
        var roots: array<cell> = [];
        var i = data.count;
        repeat (data.count) {
            i -= 1;
            roots.push(data.pages.mustGet(i));
        }
        val id = sha256Pages(roots,(data.size+126)/127,data.count);
        assert (msg.id == id) throw BAD_VMA;
        val ticket = Ticket {issuer:in.senderAddress,seq:check.seq,payer:check.payer,id,name:mint.handle};
        var scan = startCanvasScan(data.pages.mustGet(0),data.size);
        validate(mutate service,ticket,data,mutate scan,in.valueCoins);
    } catch (error) {
        answer(in.senderAddress,check.seq,check.payer,error,null);
    }
}

get fun get_limits():(int,int) { return (CANVAS_BYTES,CANVAS_STROKES); }
get fun get_upload(key:uint256):(int,int) {
    val prefix = Service.fromCell(contract.getData()).uploads.get(key);
    if (!prefix.isFound) { return (0,0); }
    val entry = prefix.loadValue().load();
    return (entry.data.load().count,entry.expires);
}
