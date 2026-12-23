import json


class NoteStore:
    def __init__(self, root):
        self.root = root

    def save(self, name, note):
        (self.root / f'{name}.json').write_text(json.dumps(note))

    def save_there(self, note):
        self.root.write_text(json.dumps(note))


def export(out_dir, rows):
    target = out_dir / 'rows.json'
    target.write_text(json.dumps(rows))
