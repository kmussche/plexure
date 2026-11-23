import plexure


def test_add():
    assert plexure.add(2, 3) == 5


def test_version():
    assert isinstance(plexure.version(), str)
