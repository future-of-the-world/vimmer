import "registry"

struct Route {
    issuers: map<uint8, address>
    names: map<uint8, address>
    installer: cell
    template: cell
}

struct ItemIdentity {
    root: address
    id: uint256
    registrar: address
}

fun registrar(c: Route, id: uint256): address {
    return c.issuers.mustGet((id >> 252) as uint8, 413);
}

fun names(c: Route, key: uint256): address {
    return c.names.mustGet((key >> 252) as uint8, 413);
}

fun itemAddress(c: Route, root: address, id: uint256): AutoDeployAddress {
    return {
        stateInit: {
            code: c.installer,
            data: ItemIdentity {
                root,
                id,
                registrar: registrar(c, id),
            }.toCell(),
        },
    };
}
