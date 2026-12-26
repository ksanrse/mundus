// The demo connector: calls one SDK op and returns a value.
// Runs inside the node's isolated connector VM (see mundus-connectors).
function main() {
  const running = mundus.time.running({});
  return { hello: "mundus", running };
}
