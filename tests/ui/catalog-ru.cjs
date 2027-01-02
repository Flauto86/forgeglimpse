const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const code = fs.readFileSync(require.resolve('../../web/app.js'), 'utf8');
const script = code.slice(code.indexOf('function projectPreview('), code.indexOf('function projectRow('));
function preview(description, fields = {}, language = 'ru') {
  const project = {source:'npm', data:{description}, ...fields};
  return vm.runInNewContext(script + '\nprojectPreview(project)', {language,project});
}
test('catalog uses Russian overview without replacing original in English', () => {
  const fields = {overview_ru:'Сравнивает две версии нотной записи и показывает расхождения.'};
  assert.equal(preview('Compare scores', fields), fields.overview_ru);
  assert.equal(preview('Compare scores', fields, 'en'), 'Compare scores');
  assert.equal(preview('Проверяет ноты в партитуре.'), 'Проверяет ноты в партитуре.');
});
test('foreign text is not a Russian summary, earlier hypothesis is labelled', () => {
  const hint = 'Можно сравнивать версии программы перед выпуском.';
  assert.equal(preview('项目', {hypothesis_ru:hint}), 'Гипотеза: '+hint);
  for(const text of [null,'', 'ライブラリ', 'проект — a library for reading and writing data', '工具支持跨平台数据处理功能 Русский']) {
    assert.match(preview(text, {overview_ru:'Not Russian'}), /^Пакет npm\. .*назначение/i);
  }
});