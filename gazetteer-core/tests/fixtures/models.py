"""Models module. Defines DataModel class (also defined in models_a through models_e)."""


class DataModel:
    """A data model class defined in multiple files to test the defined-in-many-places penalty."""

    def __init__(self, name, value):
        self.name = name
        self.value = value

    def serialize(self):
        return {"name": self.name, "value": self.value}

    def validate(self):
        return self.name is not None and self.value is not None
