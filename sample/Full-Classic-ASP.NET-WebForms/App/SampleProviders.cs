using System;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Linq;
using System.Web.Security;
using System.Web.UI.WebControls.WebParts;

namespace ClassASPNET
{
    public class SampleUser
    {
        public string Name;
        public string Password;
        public string Email;
        public string Question;
        public string Answer;
        public string[] Roles;
    }

    /// <summary>In-memory accounts. For demonstration only: a real provider must store salted hashes.</summary>
    public static class SampleUsers
    {
        public static readonly Dictionary<string, SampleUser> All = new Dictionary<string, SampleUser>(StringComparer.OrdinalIgnoreCase);

        static SampleUsers()
        {
            Reset();
        }

        public static void Reset()
        {
            All.Clear();
            Add("admin", "sample-pass", "admin@example.com", "Favourite colour?", "teal", "Administrators", "Editors");
            Add("viewer", "sample-pass", "viewer@example.com", "Favourite colour?", "grey");
        }

        public static void Add(string name, string password, string email, string question, string answer, params string[] roles)
        {
            All[name] = new SampleUser { Name = name, Password = password, Email = email, Question = question, Answer = answer, Roles = roles };
        }
    }

    public class SampleMembershipProvider : MembershipProvider
    {
        private string applicationName;
        private static readonly DateTime Created = new DateTime(2025, 1, 1, 0, 0, 0, DateTimeKind.Utc);

        public override void Initialize(string name, NameValueCollection config)
        {
            applicationName = config["applicationName"] ?? "/";
            base.Initialize(name, config);
        }

        public override string ApplicationName { get { return applicationName; } set { applicationName = value; } }
        public override bool EnablePasswordReset { get { return true; } }
        public override bool EnablePasswordRetrieval { get { return true; } }
        public override int MaxInvalidPasswordAttempts { get { return 5; } }
        public override int MinRequiredNonAlphanumericCharacters { get { return 0; } }
        public override int MinRequiredPasswordLength { get { return 6; } }
        public override int PasswordAttemptWindow { get { return 10; } }
        public override MembershipPasswordFormat PasswordFormat { get { return MembershipPasswordFormat.Clear; } }
        public override string PasswordStrengthRegularExpression { get { return ""; } }
        public override bool RequiresQuestionAndAnswer { get { return true; } }
        public override bool RequiresUniqueEmail { get { return true; } }

        public override bool ValidateUser(string username, string password)
        {
            SampleUser user;
            return SampleUsers.All.TryGetValue(username, out user) && user.Password == password;
        }

        public override bool ChangePassword(string username, string oldPassword, string newPassword)
        {
            if (!ValidateUser(username, oldPassword) || newPassword.Length < MinRequiredPasswordLength)
                return false;
            SampleUsers.All[username].Password = newPassword;
            return true;
        }

        public override bool ChangePasswordQuestionAndAnswer(string username, string password, string newPasswordQuestion, string newPasswordAnswer)
        {
            if (!ValidateUser(username, password))
                return false;
            SampleUsers.All[username].Question = newPasswordQuestion;
            SampleUsers.All[username].Answer = newPasswordAnswer;
            return true;
        }

        public override MembershipUser CreateUser(string username, string password, string email, string passwordQuestion, string passwordAnswer, bool isApproved, object providerUserKey, out MembershipCreateStatus status)
        {
            if (SampleUsers.All.ContainsKey(username))
            {
                status = MembershipCreateStatus.DuplicateUserName;
                return null;
            }
            if (SampleUsers.All.Values.Any(u => u.Email == email))
            {
                status = MembershipCreateStatus.DuplicateEmail;
                return null;
            }
            if (password.Length < MinRequiredPasswordLength)
            {
                status = MembershipCreateStatus.InvalidPassword;
                return null;
            }
            SampleUsers.Add(username, password, email, passwordQuestion, passwordAnswer);
            status = MembershipCreateStatus.Success;
            return ToUser(SampleUsers.All[username]);
        }

        public override bool DeleteUser(string username, bool deleteAllRelatedData)
        {
            return SampleUsers.All.Remove(username);
        }

        public override MembershipUser GetUser(string username, bool userIsOnline)
        {
            SampleUser user;
            return username != null && SampleUsers.All.TryGetValue(username, out user) ? ToUser(user) : null;
        }

        public override MembershipUser GetUser(object providerUserKey, bool userIsOnline)
        {
            return GetUser(Convert.ToString(providerUserKey), userIsOnline);
        }

        public override string GetUserNameByEmail(string email)
        {
            SampleUser match = SampleUsers.All.Values.FirstOrDefault(u => u.Email == email);
            return match == null ? null : match.Name;
        }

        public override MembershipUserCollection GetAllUsers(int pageIndex, int pageSize, out int totalRecords)
        {
            MembershipUserCollection users = new MembershipUserCollection();
            foreach (SampleUser user in SampleUsers.All.Values.OrderBy(u => u.Name))
                users.Add(ToUser(user));
            totalRecords = users.Count;
            return users;
        }

        public override string GetPassword(string username, string answer)
        {
            SampleUser user = SampleUsers.All[username];
            if (user.Answer != answer)
                throw new MembershipPasswordException("The answer is wrong.");
            return user.Password;
        }

        public override string ResetPassword(string username, string answer)
        {
            SampleUser user = SampleUsers.All[username];
            if (user.Answer != answer)
                throw new MembershipPasswordException("The answer is wrong.");
            user.Password = "reset-pass";
            return user.Password;
        }

        public override MembershipUserCollection FindUsersByEmail(string emailToMatch, int pageIndex, int pageSize, out int totalRecords) { throw new NotSupportedException(); }
        public override MembershipUserCollection FindUsersByName(string usernameToMatch, int pageIndex, int pageSize, out int totalRecords) { throw new NotSupportedException(); }
        public override int GetNumberOfUsersOnline() { return 1; }
        public override bool UnlockUser(string userName) { return true; }
        public override void UpdateUser(MembershipUser user) { SampleUsers.All[user.UserName].Email = user.Email; }

        private MembershipUser ToUser(SampleUser user)
        {
            return new MembershipUser(Name, user.Name, user.Name, user.Email, user.Question, "", true, false, Created, Created, Created, Created, Created);
        }
    }

    public class SampleRoleProvider : RoleProvider
    {
        public override string ApplicationName { get; set; }

        public override string[] GetRolesForUser(string username)
        {
            SampleUser user;
            return SampleUsers.All.TryGetValue(username, out user) ? user.Roles : new string[0];
        }

        public override bool IsUserInRole(string username, string roleName)
        {
            return GetRolesForUser(username).Contains(roleName);
        }

        public override string[] GetAllRoles() { return new[] { "Administrators", "Editors" }; }
        public override bool RoleExists(string roleName) { return GetAllRoles().Contains(roleName); }
        public override string[] GetUsersInRole(string roleName) { return SampleUsers.All.Values.Where(u => u.Roles.Contains(roleName)).Select(u => u.Name).ToArray(); }
        public override void CreateRole(string roleName) { throw new NotSupportedException(); }
        public override bool DeleteRole(string roleName, bool throwOnPopulatedRole) { throw new NotSupportedException(); }
        public override void AddUsersToRoles(string[] usernames, string[] roleNames) { throw new NotSupportedException(); }
        public override void RemoveUsersFromRoles(string[] usernames, string[] roleNames) { throw new NotSupportedException(); }
        public override string[] FindUsersInRole(string roleName, string usernameToMatch) { throw new NotSupportedException(); }
    }

    /// <summary>Keeps Web Parts personalization in memory, so that no SQL Server database is needed.</summary>
    public class SamplePersonalizationProvider : PersonalizationProvider
    {
        private static readonly Dictionary<string, byte[]> Store = new Dictionary<string, byte[]>();

        public override string ApplicationName { get; set; }

        protected override void LoadPersonalizationBlobs(WebPartManager webPartManager, string path, string userName, ref byte[] sharedDataBlob, ref byte[] userDataBlob)
        {
            Store.TryGetValue(path, out sharedDataBlob);
            if (!string.IsNullOrEmpty(userName))
                Store.TryGetValue(path + "|" + userName, out userDataBlob);
        }

        protected override void SavePersonalizationBlob(WebPartManager webPartManager, string path, string userName, byte[] dataBlob)
        {
            Store[string.IsNullOrEmpty(userName) ? path : path + "|" + userName] = dataBlob;
        }

        protected override void ResetPersonalizationBlob(WebPartManager webPartManager, string path, string userName)
        {
            Store.Remove(string.IsNullOrEmpty(userName) ? path : path + "|" + userName);
        }

        public override PersonalizationStateInfoCollection FindState(PersonalizationScope scope, PersonalizationStateQuery query, int pageIndex, int pageSize, out int totalRecords) { throw new NotSupportedException(); }
        public override int GetCountOfState(PersonalizationScope scope, PersonalizationStateQuery query) { return Store.Count; }
        public override int ResetState(PersonalizationScope scope, string[] paths, string[] usernames) { return 0; }
        public override int ResetUserState(string path, DateTime userInactiveSinceDate) { return 0; }
    }
}
