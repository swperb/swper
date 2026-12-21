import unittest
from temperature import c_to_f


class TemperatureTest(unittest.TestCase):
    def test_boiling(self):
        self.assertEqual(c_to_f(100), 212)

    def test_freezing(self):
        self.assertEqual(c_to_f(0), 32)


if __name__ == "__main__":
    unittest.main()
