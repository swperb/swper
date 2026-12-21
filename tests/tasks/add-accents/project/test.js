const assert = require('assert');
const { slugify } = require('./slugify');

assert.strictEqual(slugify('Hello World'), 'hello-world');
assert.strictEqual(slugify('  Many   spaces  '), 'many-spaces');
assert.strictEqual(slugify('Crème brûlée recipe'), 'creme-brulee-recipe');
assert.strictEqual(slugify('Árvore & Café'), 'arvore-cafe');
console.log('all tests passed');
