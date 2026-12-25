using System.Configuration;
using System.Data.SQLite;

namespace ClassASPNET
{
    /// <summary>Creates the small SQLite database used by SqlDataSource.</summary>
    public static class SampleDatabase
    {
        public static void Reset()
        {
            string connectionString = ConfigurationManager.ConnectionStrings["SampleDb"].ConnectionString;
            using (SQLiteConnection connection = new SQLiteConnection(connectionString))
            {
                connection.Open();
                Run(connection, "DROP TABLE IF EXISTS Customers");
                Run(connection, "CREATE TABLE Customers (Id INTEGER PRIMARY KEY, Company TEXT NOT NULL, City TEXT NOT NULL, Orders INTEGER NOT NULL)");
                string[] rows = { "Alfreds Futterkiste|Berlin|6", "Around the Horn|London|13", "Berglunds snabbkop|Lulea|18", "Consolidated Holdings|London|3", "Drachenblut|Aachen|7" };
                using (SQLiteCommand command = new SQLiteCommand("INSERT INTO Customers (Company, City, Orders) VALUES (@company, @city, @orders)", connection))
                {
                    foreach (string row in rows)
                    {
                        string[] parts = row.Split('|');
                        command.Parameters.Clear();
                        command.Parameters.AddWithValue("@company", parts[0]);
                        command.Parameters.AddWithValue("@city", parts[1]);
                        command.Parameters.AddWithValue("@orders", int.Parse(parts[2]));
                        command.ExecuteNonQuery();
                    }
                }
            }
        }

        private static void Run(SQLiteConnection connection, string sql)
        {
            using (SQLiteCommand command = new SQLiteCommand(sql, connection))
                command.ExecuteNonQuery();
        }
    }
}
