import test from 'node:test';
import assert from 'node:assert/strict';
import {loadingHints} from '../../runtime/wwwroot/loading-quotes.js';

test('hints respect the appearance filter and skip the current hint',()=>{
  const source='\uFEFF# comment\r\none\ntwo (\none';
  const next=loadingHints(source,false,()=>0);
  assert.deepEqual([next(),next(),next()],['one','two','one']);
  assert.equal(loadingHints(source,true)(),'one');
  assert.equal(loadingHints('# empty',false)(),'');
});
