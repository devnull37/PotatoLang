class Store:
    def __init__(self):
        with open('store.db') as file:
            self.data = file.read()


def ready():
    return True
