# Vendored browser libraries

Inlined into every card the server ships: a card is one HTML file with
no outside script.

| file | package | version | license |
| :--- | :--- | :--- | :--- |
| fixi.js | bigskysoftware/fixi (fixi.js) | 0.9.4 | 0BSD |
| ext-apps.js | @modelcontextprotocol/ext-apps (dist/src/app-with-deps.js) | 2.0.4 | MIT |

`ext-apps.js` is an ES module that ends in one `export{…}`; the server
turns that into `globalThis.ExtApps` when it builds a card.
