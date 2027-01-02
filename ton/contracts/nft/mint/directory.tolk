import "routing"
import "../metadata"

struct Directory {
    config: Cell<Route>
    prefix: cell
    extension: cell
}

fun onInternalMessage(in: InMessage) {
    assert (in.body.isEmpty()) throw 413;
}

get fun get_nft_address_by_index(id: uint256): address {
    return itemAddress(
        Directory.fromCell(contract.getData()).config.load(),
        contract.getAddress(),
        id,
    ).calculateAddress();
}

get fun get_item_cells(): int {
    val (cells, _, _) = Directory
        .fromCell(contract.getData())
        .config
        .load()
        .template
        .calculateSizeStrict(256);
    return cells;
}

get fun get_routes(): cell {
    return Directory.fromCell(contract.getData()).config;
}

get fun get_item_template(): cell {
    return Directory.fromCell(contract.getData()).config.load().template;
}

get fun get_collection_data(): (int, cell, any_address) {
    return (-1, collectionMetadata(), createAddressNone());
}

get fun get_nft_content(index: uint256, individualContent: cell): cell {
    val settings = Directory.fromCell(contract.getData());
    var image = beginCell().storeUint(0, 8).storeSlice(settings.prefix.beginParse());
    var shift = 256;
    repeat (64) {
        shift -= 4;
        val digit = (index >> shift) & 15;
        image.storeUint(digit + (digit < 10 ? 48 : 87), 8);
    }
    image.storeSlice(settings.extension.beginParse());
    var fields: map<uint256, cell> = [];
    fields.set("name".sha256(), snakeText(individualContent.beginParse()));
    fields.set(
        "description".sha256(),
        snakeText("An on-chain VimmerAssembly drawing.".literalSlice()),
    );
    fields.set("image".sha256(), image.endCell());
    return OnchainContent { fields }.toCell();
}
