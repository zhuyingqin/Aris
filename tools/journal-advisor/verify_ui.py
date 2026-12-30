"""Offline Edge smoke test. Run from the directory containing draft/ and stage/."""
import csv
import os
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

root = Path(os.environ.get('JOURNAL_TEST_PACKAGE', 'draft')).resolve()
sys.path.insert(0, str(root))
os.environ.update(SOMNIQ_PLUGIN_ROOT=str(root), SOMNIQ_PLUGIN_DATA=str(Path('stage').resolve()))
import server


TOOLS = {'elsevier_journal_' + key: getattr(server, 'tool_' + key)
         for key in ('fields', 'search', 'lookup')}


def check_split(page, side, delta):
    grip = page.locator('#' + side + 'Split')
    button = grip.locator('button')
    x = grip.bounding_box()['x'] + 5
    panel = page.locator('#side' if side == 'left' else '#detail')
    start = panel.bounding_box()['width']
    page.mouse.move(x, 200)
    page.mouse.down()
    page.mouse.move(x + delta, 200, steps=8)
    page.mouse.up()
    width = start + abs(delta)
    assert panel.bounding_box()['width'] == width
    assert page.evaluate('savedView.' + side + 'Width') == width
    button.click()
    assert not panel.is_visible()
    button.click()
    assert panel.bounding_box()['width'] == width
    grip.focus()
    page.keyboard.press('ArrowRight')
    assert panel.bounding_box()['width'] == width + (20 if side == 'left' else -20)
    grip.dblclick(position={'x': 5, 'y': 190})
    assert panel.bounding_box()['width'] == start


def check_pager(page):
    pager = page.locator('#pager')
    current = pager.locator('[aria-current=page]')
    jump = pager.locator('input')
    last = int(pager.locator('.pg-pages button:not(.pg-arrow)').last.inner_text())
    assert pager.locator('.pg-prev').is_disabled() and last > 126
    pager.locator('.pg-next').click()
    page.wait_for_selector('#scroll[aria-busy=false]')
    assert current.inner_text() == '2' and pager.locator('.pg-next').evaluate('el => el === document.activeElement')
    assert pager.locator('.pg-range b').inner_text() == '26–50'
    jump.fill(str(last + 1))
    jump.press('Enter')
    assert jump.evaluate('el => !el.validity.valid') and current.inner_text() == '2'
    jump.fill('123')
    jump.press('Enter')
    page.wait_for_selector('#scroll[aria-busy=false]')
    assert current.inner_text() == '123' and pager.locator('.pg-gap').count() == 2
    for width in (1024, 390, 320):
        page.set_viewport_size({'width': width, 'height': 840})
        assert pager.evaluate('el => el.scrollWidth <= el.clientWidth && el.offsetHeight <= 54')
        assert current.is_visible() and jump.is_visible()
    jump.fill(str(last))
    pager.locator('.pg-field button').click()
    page.wait_for_selector('#scroll[aria-busy=false]')
    assert current.inner_text() == str(last) and pager.locator('.pg-next').is_disabled()
    assert pager.evaluate('el => el.scrollWidth <= el.clientWidth')
    page.set_viewport_size({'width': 1760, 'height': 920})
    pager.locator('.pg-pages button:not(.pg-arrow)').first.click()
    page.wait_for_selector('#scroll[aria-busy=false]')
    assert current.inner_text() == '1'


def check_page(browser, lang):
    page = browser.new_page(offline=True, viewport={'width': 1760, 'height': 920})
    errors = []
    page.on('pageerror', lambda e: errors.append(str(e)))
    page.expose_function('localQuery', lambda name, args: {'structured': TOOLS[name](args)})
    page.add_init_script('''window.somniq = {
        ready: async () => ({locale: location.hash.slice(1)}),
        set: async (_, view) => {window.savedView=view}, tool: window.localQuery
    }''')
    page.goto((root / 'page/index.html').as_uri() + '#' + lang)
    page.wait_for_selector('.jtitle')
    check_pager(page)
    page.fill('#q', 'TNNLS')
    page.wait_for_selector('.jtitle:has-text("Neural Networks and Learning")')
    assert not page.locator('#pager').is_visible()
    assert '75' in page.inner_text('td.time-cell')
    page.click('#vCard')
    assert '75' in page.inner_text('.reviewLine')
    page.click('.jtitle')
    page.wait_for_selector('#detail .cup')
    assert page.locator('.cup').bounding_box()['y'] < 300
    assert '21–56' in page.inner_text('#detail')
    assert all(v in page.inner_text('.cup') for v in ('75', '244', 'n=7', 'n=4'))
    check_split(page, 'left', 60)
    check_split(page, 'right', -94)
    page.keyboard.press('Escape')
    page.click('#reset')
    page.wait_for_selector('#scroll[aria-busy=false]')
    for key, val in [('publisherFilter', 'IEEE'), ('commentLimit', '90'), ('sort', 'letpubFirstDays')]:
        page.select_option('#' + key, val)
        page.wait_for_selector('#scroll[aria-busy=false]')
    page.click('#vTable')
    values = page.locator('td.time-cell strong').all_inner_texts()
    days = [float(v.split()[0]) for v in values]
    assert len(days) == 25 and days == sorted(days) and max(days) <= 90
    page.click('#vCard')
    assert page.locator('.reviewLine strong').all_inner_texts() == values
    with page.expect_download() as download:
        page.click('#export')
    with download.value.path().open(encoding='utf-8-sig', newline='') as f:
        rows = list(csv.reader(f))
    assert len(rows) == 26 and all(len(row) == len(rows[0]) for row in rows)
    page.set_viewport_size({'width': 390, 'height': 840})
    page.click('#filtersOpen')
    page.click('#filtersClose')
    assert not errors, errors
    page.close()
    print('PASS:', lang, 'pagination, resizing, folding, timing, filters, sorting, export')


if __name__ == '__main__':
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel='msedge')
        for locale in ('cn', 'en'):
            check_page(browser, locale)
        browser.close()
