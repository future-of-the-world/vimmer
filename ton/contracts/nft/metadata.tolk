// TEP-64 on-chain content: 0x00 followed by a dictionary of SnakeData cells.
struct (0x00) OnchainContent { fields: map<uint256, cell> }

fun snakeText(value: slice): cell {
    return beginCell().storeUint(0, 8).storeSlice(value).endCell();
}

fun collectionMetadata(): cell {
    var fields: map<uint256, cell> = [];
    fields.set("name".sha256(), snakeText("Vimmer".literalSlice()));
    fields.set("description".sha256(), snakeText("Drawings stored on TON in VimmerAssembly format.".literalSlice()));
    return OnchainContent {fields}.toCell();
}

fun drawingMetadata(handle: cell, art: cell): cell {
    var fields: map<uint256, cell> = [];
    fields.set("name".sha256(), snakeText(handle.beginParse()));
    fields.set("description".sha256(), snakeText("An on-chain VimmerAssembly drawing.".literalSlice()));
    // The original bytes are the tail of this custom binary SnakeData field.
    fields.set("vma".sha256(), beginCell().storeUint(0, 8).storeRef(art).endCell());
    return OnchainContent {fields}.toCell();
}
